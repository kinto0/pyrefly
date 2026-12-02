/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::fmt;

use dupe::Dupe;
use pyrefly_derive::TypeEq;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_python::dunder;
use pyrefly_types::dimension::Int;
use pyrefly_util::display::DisplayWith;
use ruff_python_ast::name::Name;
use ruff_text_size::TextRange;
use starlark_map::small_map::SmallMap;

use crate::alt::answers::LookupAnswer;
use crate::alt::answers_solver::AnswersSolver;
use crate::alt::class::class_field::ClassField;
use crate::alt::class::class_field::ClassFieldVariance;
use crate::alt::types::class_bases::ClassBases;
use crate::config::error_kind::ErrorKind;
use crate::error::collector::ErrorCollector;
use crate::types::callable::Callable;
use crate::types::callable::Params;
use crate::types::class::Class;
use crate::types::env::TypeEnv;
use crate::types::function::FuncDefId;
use crate::types::function::FuncMetadata;
use crate::types::quantified::Quantified;
use crate::types::quantified::QuantifiedKind;
use crate::types::tuple::Tuple;
use crate::types::type_var::PreInferenceVariance;
use crate::types::type_var::Restriction;
use crate::types::type_var::Variance;
use crate::types::types::CallableView;
use crate::types::types::TParams;
use crate::types::types::Type;

#[derive(Debug, Clone, PartialEq, Eq, TypeEq, Default, Visit, VisitMut)]
pub struct VarianceMap(SmallMap<Name, Variance>);

static EMPTY_VARIANCE_MAP: VarianceMap = VarianceMap(SmallMap::new());

impl<'e> DisplayWith<dyn TypeEnv + 'e> for VarianceMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, _env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        write!(f, "{{")?;
        for (key, value) in self.0.iter() {
            write!(f, "{key}: {value}, ")?;
        }
        write!(f, "}}")
    }
}

impl VarianceMap {
    pub fn empty() -> &'static Self {
        &EMPTY_VARIANCE_MAP
    }

    pub fn get(&self, parameter: &Name) -> Variance {
        self.0
            .get(parameter)
            .copied()
            .unwrap_or(Variance::Invariant)
    }
}

#[derive(Clone, PartialEq, Eq)]
enum VarianceSource<'a> {
    Base(Option<usize>),
    Method(Cow<'a, Name>, Option<Cow<'a, FuncDefId>>),
    DataField(Cow<'a, Name>),
}

impl VarianceSource<'_> {
    fn into_owned(self) -> VarianceSource<'static> {
        match self {
            Self::Base(position) => VarianceSource::Base(position),
            Self::Method(name, metadata) => VarianceSource::Method(
                Cow::Owned(name.into_owned()),
                metadata.map(|metadata| Cow::Owned(metadata.into_owned())),
            ),
            Self::DataField(name) => VarianceSource::DataField(Cow::Owned(name.into_owned())),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct VarianceWitness {
    source: VarianceSource<'static>,
    variance: Variance,
}

struct VarianceRequirement {
    variance: Variance,
    /// The declaration from the class's own type parameter list, read once. An occurrence
    /// reaches this entry by parameter identity alone, and the `Quantified` it carries can
    /// hold stale inline variance, so classification must not read the occurrence.
    declared: Option<Variance>,
    covariant: Option<VarianceWitness>,
    contravariant: Option<VarianceWitness>,
    /// Occurrences that contradict the declaration, in traversal order and coalesced per
    /// member. Each entry can be reported at its own range, so one suppressed site does not
    /// hide the others. Only an explicitly covariant or contravariant declaration collects
    /// these: an invariant one admits every direction, and an undeclared parameter is
    /// inferred rather than checked.
    bad_uses: Vec<VarianceWitness>,
}

impl VarianceRequirement {
    fn witnesses(&self) -> impl Iterator<Item = &VarianceWitness> {
        self.covariant.iter().chain(
            self.contravariant
                .iter()
                .filter(|witness| self.covariant.as_ref() != Some(*witness)),
        )
    }

    fn record(&mut self, variance: Variance, source: VarianceSource<'_>) {
        self.variance = self.variance.union(variance);
        if let Some(declared @ (Variance::Covariant | Variance::Contravariant)) = self.declared
            && declared.union(variance) != declared
        {
            // The walk visits one member at a time, so a member that mentions the
            // parameter repeatedly arrives as a run. Merging into the last entry
            // collapses that run without rescanning the list.
            match self.bad_uses.last_mut() {
                Some(last) if last.source == source => {
                    last.variance = last.variance.union(variance);
                }
                _ => self.bad_uses.push(VarianceWitness {
                    variance,
                    source: source.clone().into_owned(),
                }),
            }
        }
        // Keep the first witness per direction, preferring a directional use over an invariant one.
        let covariant = matches!(variance, Variance::Covariant | Variance::Invariant)
            && self.covariant.as_ref().is_none_or(|site| {
                site.variance == Variance::Invariant && variance == Variance::Covariant
            });
        let contravariant = matches!(variance, Variance::Contravariant | Variance::Invariant)
            && self.contravariant.as_ref().is_none_or(|site| {
                site.variance == Variance::Invariant && variance == Variance::Contravariant
            });
        if covariant || contravariant {
            let witness = VarianceWitness {
                variance,
                source: source.into_owned(),
            };
            if covariant {
                self.covariant = Some(witness.clone());
            }
            if contravariant {
                self.contravariant = Some(witness);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct VarianceViolation {
    pub range: TextRange,
    pub var_name: Name,
    pub position_variance: Variance,
    pub declared_variance: PreInferenceVariance,
}

impl VarianceViolation {
    pub fn format_message(&self) -> String {
        format!(
            "Type variable `{}` is {} but is used in {} position",
            self.var_name, self.declared_variance, self.position_variance
        )
    }
}

fn declared_variance(param: &Quantified) -> Option<Variance> {
    match param.variance() {
        PreInferenceVariance::Covariant => Some(Variance::Covariant),
        PreInferenceVariance::Contravariant => Some(Variance::Contravariant),
        PreInferenceVariance::Invariant => Some(Variance::Invariant),
        PreInferenceVariance::Undefined => None,
    }
}

/// A concrete direction discovered by structural inference.
///
/// Unlike [`Variance`], this type deliberately has no bivariant case: the inference
/// algorithm represents "no evidence yet" as [`InferenceState::Unresolved`] rather than
/// conflating it with a variance direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectionalVariance {
    Covariant,
    Contravariant,
    Invariant,
}

impl DirectionalVariance {
    fn from_direction(variance: Variance) -> Self {
        match variance {
            Variance::Covariant => Self::Covariant,
            Variance::Contravariant => Self::Contravariant,
            Variance::Invariant => Self::Invariant,
            Variance::Bivariant => {
                unreachable!("combining nonempty directions cannot yield an empty direction")
            }
        }
    }
}

impl From<DirectionalVariance> for Variance {
    fn from(variance: DirectionalVariance) -> Self {
        match variance {
            DirectionalVariance::Covariant => Self::Covariant,
            DirectionalVariance::Contravariant => Self::Contravariant,
            DirectionalVariance::Invariant => Self::Invariant,
        }
    }
}

/// Structural variance inference is a fixpoint that starts with no evidence for
/// each inferred parameter. An unresolved recursive generic edge can still
/// produce directionally useful evidence because the legacy composition treats
/// bivariant/no evidence as identity, but that evidence is provisional: a later
/// iteration may resolve the edge to the opposite direction. Grounded evidence
/// therefore takes precedence over provisional evidence, while evidence within
/// either category can strengthen from co- or contravariant to invariant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InferenceState {
    /// No structural occurrence has contributed a direction yet.
    Unresolved,
    /// Evidence whose path crossed an inferred generic parameter that was not yet grounded.
    /// A later fixpoint iteration may therefore change its direction.
    Provisional(DirectionalVariance),
    /// Evidence whose entire path uses known generic-parameter directions.
    /// It can strengthen to invariant, but never needs to be retracted.
    Grounded(DirectionalVariance),
}

impl InferenceState {
    fn from_quantified(param: &Quantified) -> Self {
        match param.variance() {
            PreInferenceVariance::Covariant => Self::Grounded(DirectionalVariance::Covariant),
            PreInferenceVariance::Contravariant => {
                Self::Grounded(DirectionalVariance::Contravariant)
            }
            PreInferenceVariance::Invariant => Self::Grounded(DirectionalVariance::Invariant),
            PreInferenceVariance::Undefined => Self::Unresolved,
        }
    }

    fn effective(self) -> Variance {
        self.direction().map_or(Variance::Bivariant, Into::into)
    }

    fn merge(self, incoming: Self) -> Self {
        match (self, incoming) {
            (state, Self::Unresolved) | (Self::Unresolved, state) => state,
            (Self::Provisional(left), Self::Provisional(right)) => Self::Provisional(
                DirectionalVariance::from_direction(Variance::from(left).union(right.into())),
            ),
            (Self::Provisional(_), Self::Grounded(grounded)) => Self::Grounded(grounded),
            (Self::Grounded(grounded), Self::Provisional(_)) => Self::Grounded(grounded),
            (Self::Grounded(left), Self::Grounded(right)) => Self::Grounded(
                DirectionalVariance::from_direction(Variance::from(left).union(right.into())),
            ),
        }
    }

    fn direction(self) -> Option<DirectionalVariance> {
        match self {
            Self::Unresolved => None,
            Self::Provisional(variance) | Self::Grounded(variance) => Some(variance),
        }
    }
}

/// Direction and provenance accumulated along a path from a class member or base to a type
/// parameter occurrence.
///
/// An absent direction lets base-class traversal defer choosing one until it crosses a generic
/// parameter. Provisional provenance is sticky: composing with a grounded nested parameter
/// cannot make an earlier unresolved edge grounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VariancePath {
    direction: Option<DirectionalVariance>,
    grounded: bool,
}

impl VariancePath {
    fn identity() -> Self {
        Self {
            direction: None,
            grounded: true,
        }
    }

    fn grounded(variance: DirectionalVariance) -> Self {
        Self {
            direction: Some(variance),
            grounded: true,
        }
    }

    fn compose(self, parameter: InferenceState) -> Self {
        match parameter {
            InferenceState::Grounded(variance) => self.compose_direction(variance),
            InferenceState::Provisional(variance) => self.compose_direction(variance).provisional(),
            InferenceState::Unresolved => self.provisional(),
        }
    }

    fn compose_direction(self, variance: DirectionalVariance) -> Self {
        Self {
            direction: Some(match self.direction {
                None => variance,
                Some(outer) => DirectionalVariance::from_direction(
                    Variance::from(outer).compose(variance.into()),
                ),
            }),
            ..self
        }
    }

    fn invert(self) -> Self {
        self.compose_direction(DirectionalVariance::Contravariant)
    }

    fn provisional(self) -> Self {
        Self {
            grounded: false,
            ..self
        }
    }

    fn into_state(self) -> InferenceState {
        match (self.direction, self.grounded) {
            (None, _) => InferenceState::Unresolved,
            (Some(variance), true) => InferenceState::Grounded(variance),
            (Some(variance), false) => InferenceState::Provisional(variance),
        }
    }
}

// Map membership, including grounded entries, determines which parameters are inferred.
type InferenceMap = SmallMap<Quantified, InferenceState>;

// The reachable classes and their parameter environments, in discovery order.
type VarianceEnv = SmallMap<Class, InferenceMap>;

fn initial_inference_map(tparams: Option<&TParams>) -> InferenceMap {
    tparams
        .into_iter()
        .flat_map(TParams::iter)
        .filter(|param| declared_variance(param).is_none())
        .map(|param| (param.clone(), InferenceState::Unresolved))
        .collect()
}

#[derive(Clone, Copy)]
enum VarianceMode<'a> {
    Infer,
    Validate(&'a Class),
}

impl VarianceMode<'_> {
    fn given(self, class: &Class, param: &Quantified) -> Option<Variance> {
        match self {
            Self::Validate(root) if root == class => None,
            _ => declared_variance(param),
        }
    }
}

#[derive(Clone, Copy)]
enum VariancePhase {
    Structural,
    Nominal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignatureContext {
    Value,
    Member,
    UnionArm,
}

impl SignatureContext {
    fn skips_receiver(self, view: &CallableView<'_>) -> bool {
        view.bound
            || match view.metadata {
                Some(metadata) => self != Self::Value && !metadata.flags.is_staticmethod,
                None => self == Self::Member,
            }
    }
}

impl<Ans: LookupAnswer> AnswersSolver<'_, '_, Ans> {
    /// Visit just the union members that can contribute to its type. Absorption uses only
    /// facts independent of the variance fixpoint and never uses gradual assignability.
    fn variance_union_members<'a>(
        &'a self,
        mode: VarianceMode<'a>,
        members: &'a [Type],
    ) -> impl Iterator<Item = &'a Type> {
        let object = members.iter().position(Type::is_object);
        members
            .iter()
            .enumerate()
            .filter_map(move |(index, member)| {
                if let Some(object) = object {
                    return (index == object).then_some(member);
                }
                let can_affect_variance = match member {
                    Type::Quantified(q) => q.is_type_var(),
                    Type::ClassType(cls) => !cls.targs().is_empty(),
                    _ => false,
                };
                let absorbed = can_affect_variance
                    && members.iter().enumerate().any(|(i, other)| {
                        i != index
                            && matches!(other, Type::ClassType(_))
                            && self.variance_absorbs(mode, other, member)
                            && (i < index || !self.variance_absorbs(mode, member, other))
                    });
                (!absorbed).then_some(member)
            })
    }

    fn variance_absorbs(&self, mode: VarianceMode<'_>, absorber: &Type, member: &Type) -> bool {
        if absorber.is_object() || member.is_never() {
            return true;
        }
        match (absorber, member) {
            (Type::ClassType(absorber_class), Type::Quantified(q)) if q.is_type_var() => {
                let absorbs_bound = |bound: &Type| match bound {
                    Type::ClassType(bound_class) => {
                        (!absorber_class.class_object().has_tparams(self)
                            || !bound_class.class_object().has_tparams(self))
                            && self.variance_absorbs(mode, absorber, bound)
                    }
                    _ => false,
                };
                match q.restriction_in(self) {
                    Restriction::Bound(bound) => absorbs_bound(bound),
                    Restriction::Constraints(bounds) => {
                        !bounds.is_empty() && bounds.iter().all(absorbs_bound)
                    }
                    Restriction::Unrestricted | Restriction::ShapeExtension(_) => false,
                }
            }
            (Type::ClassType(absorber), Type::ClassType(member)) => {
                let target = absorber.class_object();
                if self.get_metadata_for_class(target).is_protocol() {
                    return false;
                }
                if target == member.class_object() {
                    let Some(tparams) = self.get_class_tparams(target) else {
                        return absorber.targs().is_empty() && member.targs().is_empty();
                    };
                    absorber.targs().len() == member.targs().len()
                        && tparams.len() == absorber.targs().len()
                        && tparams
                            .iter()
                            .zip(absorber.targs().as_slice())
                            .zip(member.targs().as_slice())
                            .all(|((param, want), got)| {
                                got == want
                                    || (param.is_type_var()
                                        && mode.given(target, param) == Some(Variance::Covariant)
                                        && tparams
                                            .iter()
                                            .filter(|p| p.name() == param.name())
                                            .count()
                                            == 1
                                        && self.variance_absorbs(mode, want, got))
                            })
                } else {
                    !target.has_tparams(self) && self.has_superclass(member.class_object(), target)
                }
            }
            _ => false,
        }
    }

    fn on_tuple(
        &self,
        mode: VarianceMode<'_>,
        tuple: &Tuple,
        path: VariancePath,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        match tuple {
            Tuple::Concrete(concrete_types) => {
                for ty in concrete_types {
                    self.on_type(mode, path, ty, on_edge, on_var);
                }
            }
            Tuple::Unbounded(unbounded_ty) => {
                self.on_type(mode, path, unbounded_ty, on_edge, on_var);
            }
            Tuple::Unpacked(boxed_parts) => {
                let (before, middle, after) = boxed_parts.parts();
                for ty in before {
                    self.on_type(mode, path, ty, on_edge, on_var);
                }
                self.on_type(mode, path, middle, on_edge, on_var);
                for ty in after {
                    self.on_type(mode, path, ty, on_edge, on_var);
                }
            }
        }
    }

    fn on_int(
        &self,
        mode: VarianceMode<'_>,
        dim: &Int,
        path: VariancePath,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        match dim {
            Int::Literal(_) | Int::Int => {}
            Int::Symbolic(ty) => {
                self.on_type(
                    mode,
                    path.compose_direction(DirectionalVariance::Invariant),
                    ty,
                    on_edge,
                    on_var,
                );
            }
            Int::Abs(value) => self.on_int(mode, value, path, on_edge, on_var),
            Int::Add(left, right)
            | Int::Sub(left, right)
            | Int::Mul(left, right)
            | Int::FloorDiv(left, right)
            | Int::Pow(left, right) => {
                self.on_int(mode, left, path, on_edge, on_var);
                self.on_int(mode, right, path, on_edge, on_var);
            }
        }
    }

    fn on_type(
        &self,
        mode: VarianceMode<'_>,
        path: VariancePath,
        typ: &Type,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        let mut is_callable = false;
        for signature in typ.toplevel_callable_views() {
            self.on_callable(
                mode,
                path,
                &signature,
                SignatureContext::Value,
                on_edge,
                on_var,
            );
            is_callable = true;
        }
        if is_callable {
            return;
        }

        match typ {
            Type::Type(t) => {
                self.on_type(mode, path, t, on_edge, on_var);
            }
            Type::ClassType(class) => {
                for (param, ty) in class.targs().iter_paired() {
                    let variance = on_edge(class.class_object(), param);
                    self.on_type(mode, path.compose(variance), ty, on_edge, on_var);
                }
            }
            Type::Quantified(q) => on_var(q, path.into_state()),
            Type::Union(f) => {
                for ty in self.variance_union_members(mode, &f.members) {
                    self.on_type(mode, path, ty, on_edge, on_var);
                }
            }
            Type::DataFrame(schema) => {
                self.on_type(mode, path, &schema.underlying_type(), on_edge, on_var);
            }
            Type::Series(schema) => {
                self.on_type(mode, path, &schema.underlying_type(), on_edge, on_var);
            }
            Type::Tuple(t) => {
                self.on_tuple(mode, t, path, on_edge, on_var);
            }
            Type::Concatenate(prefix, inner) => {
                for param in prefix {
                    self.on_type(mode, path, param.ty(), on_edge, on_var);
                }
                self.on_type(mode, path, inner, on_edge, on_var);
            }
            Type::ParamSpecValue(params) => {
                for param in params.items() {
                    self.on_type(mode, path, param.as_type(), on_edge, on_var);
                }
            }
            Type::Unpack(inner, _) => {
                self.on_type(mode, path, inner, on_edge, on_var);
            }
            Type::Int(dim) => {
                // Symbolic integer expressions contain types, all invariant.
                self.on_int(mode, dim, path, on_edge, on_var);
            }
            _ => {}
        }
    }

    fn on_callable(
        &self,
        mode: VarianceMode<'_>,
        path: VariancePath,
        signature: &CallableView<'_>,
        context: SignatureContext,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        let on_var = &mut |q: &Quantified, variance| {
            if !signature
                .binders
                .is_some_and(|binders| binders.iter().any(|binder| binder == q))
            {
                on_var(q, variance);
            }
        };
        let callable = signature.callable;
        let skip_receiver = context.skips_receiver(signature);
        // Walk return type covariantly.
        self.on_type(mode, path, &callable.ret, on_edge, on_var);

        // Walk parameters contravariantly. Receiver-bound methods skip their first parameter
        // because lookup either binds it from dynamic dispatch or requantifies it for class access.
        match &callable.params {
            Params::List(param_list) | Params::Partial(param_list) => {
                for param in param_list.items().iter().skip(usize::from(skip_receiver)) {
                    self.on_type(mode, path.invert(), param.as_type(), on_edge, on_var);
                }
            }
            Params::Ellipsis | Params::Materialization => {
                // Unknown params
            }
            Params::ParamSpec(prefix, param_spec) => {
                for p in prefix.iter().skip(usize::from(skip_receiver)) {
                    self.on_type(mode, path.invert(), p.ty(), on_edge, on_var);
                }
                self.on_type(mode, path.invert(), param_spec, on_edge, on_var);
            }
        }
    }

    fn on_member(
        &self,
        mode: VarianceMode<'_>,
        ty: &Type,
        member: (&Name, bool),
        context: SignatureContext,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState, VarianceSource<'_>),
    ) {
        if let Type::Union(union) = ty {
            if member.1 {
                for arm in self.variance_union_members(mode, &union.members) {
                    self.on_member(
                        mode,
                        arm,
                        member,
                        SignatureContext::UnionArm,
                        on_edge,
                        on_var,
                    );
                }
            } else {
                // Do not let an omitted data arm absorb a callable before classifying it.
                for arm in &union.members {
                    self.on_member(
                        mode,
                        arm,
                        member,
                        SignatureContext::UnionArm,
                        on_edge,
                        on_var,
                    );
                }
            }
            return;
        }
        let mut signatures = ty.toplevel_callable_views().peekable();
        let (name, include_data) = member;
        if signatures.peek().is_none() {
            // A non-callable branch is data, even when a sibling has a method signature.
            if include_data {
                self.on_type(
                    mode,
                    VariancePath::grounded(DirectionalVariance::Covariant),
                    ty,
                    on_edge,
                    &mut |q, state| {
                        on_var(q, state, VarianceSource::DataField(Cow::Borrowed(name)))
                    },
                );
            }
        } else {
            for signature in signatures {
                self.on_callable(
                    mode,
                    VariancePath::grounded(DirectionalVariance::Covariant),
                    &signature,
                    context,
                    on_edge,
                    &mut |q, state| {
                        on_var(
                            q,
                            state,
                            VarianceSource::Method(
                                Cow::Borrowed(name),
                                signature
                                    .metadata
                                    .and_then(|metadata| metadata.kind.as_func_def_id())
                                    .map(Cow::Borrowed),
                            ),
                        )
                    },
                );
            }
        }
        if let Some(getter) = ty.is_property_setter_with_getter() {
            self.on_member(
                mode,
                &getter,
                member,
                SignatureContext::Member,
                on_edge,
                on_var,
            );
        }
    }

    fn on_class(
        &self,
        mode: VarianceMode<'_>,
        without_data_fields: Option<&Class>,
        class: &Class,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState, VarianceSource<'_>),
    ) {
        fn is_private_field(name: &Name) -> bool {
            let starts_with_underscore = name.starts_with('_');
            let ends_with_double_underscore = name.ends_with("__");

            starts_with_underscore && !ends_with_double_underscore
        }

        for (base_type, position) in self
            .get_base_types_for_class(class)
            .iter_all_with_positions()
        {
            // A base contributes only the variance of its own parameters, so start
            // with the composition identity rather than adding a positional direction.
            self.on_type(
                mode,
                VariancePath::identity(),
                &self.heap.mk_class_type(base_type.clone()),
                on_edge,
                &mut |q, state| on_var(q, state, VarianceSource::Base(position)),
            );
        }

        let fields = self.get_class_field_map(class);

        // todo zeina: check if we need to check for things like __init_subclass__
        // in pyre 1, we didn't need to.
        for (name, field) in fields.iter() {
            if name == &dunder::INIT || name == &dunder::NEW {
                continue;
            }

            match field.variance_inference() {
                ClassFieldVariance::Method(ty) | ClassFieldVariance::Property(ty) => {
                    self.on_member(
                        mode,
                        ty,
                        (name, without_data_fields != Some(class)),
                        SignatureContext::Member,
                        on_edge,
                        on_var,
                    );
                }
                ClassFieldVariance::Field { ty, read_only }
                    if without_data_fields != Some(class) =>
                {
                    let variance = if is_private_field(name) || read_only || field.is_final() {
                        DirectionalVariance::Covariant
                    } else {
                        DirectionalVariance::Invariant
                    };
                    self.on_type(
                        mode,
                        VariancePath::grounded(variance),
                        ty,
                        on_edge,
                        &mut |q, state| {
                            on_var(q, state, VarianceSource::DataField(Cow::Borrowed(name)))
                        },
                    );
                }
                ClassFieldVariance::Field { .. } => {}
            }
        }
    }
}

/// Check a type variable for variance violations.
fn check_typevar(
    name: &Name,
    position_variance: Variance,
    declared_variance: PreInferenceVariance,
    range: TextRange,
    violations: &mut Vec<VarianceViolation>,
) {
    let is_valid = position_variance == Variance::Bivariant
        || match declared_variance {
            PreInferenceVariance::Covariant => position_variance == Variance::Covariant,
            PreInferenceVariance::Contravariant => position_variance == Variance::Contravariant,
            // Invariant type variables can be used in any position (covariant, contravariant, or both)
            PreInferenceVariance::Invariant => true,
            // PEP695: variance will be inferred, no check needed
            PreInferenceVariance::Undefined => true,
        };
    if !is_valid {
        violations.push(VarianceViolation {
            range,
            var_name: name.clone(),
            position_variance,
            declared_variance,
        });
    }
}

impl<'ctx, 'answer, Ans: LookupAnswer> AnswersSolver<'ctx, 'answer, Ans> {
    fn infer_variance(
        &self,
        without_data_fields: Option<&Class>,
        class: &Class,
        initial: InferenceMap,
    ) -> VarianceEnv {
        let mut env = VarianceEnv::new();
        env.insert(class.dupe(), initial);
        self.discover_variance_classes(without_data_fields, class, &mut env);
        self.variance_fixpoint(without_data_fields, &mut env, VariancePhase::Structural);

        // At convergence, provisional directions are real inputs to argument comparison.
        // An unanswered slot still compares invariantly when used as a nominal argument.
        // Preserve completed directions, then let those comparisons only strengthen them.
        let mut nominal = false;
        for params in env.values_mut() {
            for state in params.values_mut() {
                match *state {
                    InferenceState::Provisional(direction) => {
                        *state = InferenceState::Grounded(direction);
                        nominal = true;
                    }
                    InferenceState::Unresolved => nominal = true,
                    InferenceState::Grounded(_) => {}
                }
            }
        }
        if nominal {
            self.variance_fixpoint(without_data_fields, &mut env, VariancePhase::Nominal);
        }
        env
    }

    // Discover all peers before taking evidence so every recursive slot starts in the same round.
    fn discover_variance_classes(
        &self,
        without_data_fields: Option<&Class>,
        class: &Class,
        env: &mut VarianceEnv,
    ) {
        self.on_class(
            VarianceMode::Infer,
            without_data_fields,
            class,
            &mut |dependency, _| {
                if !env.contains_key(dependency) {
                    let initial =
                        initial_inference_map(self.get_class_tparams(dependency).map(|p| &**p));
                    let needs_inference = !initial.is_empty();
                    env.insert(dependency.dupe(), initial);
                    if needs_inference {
                        self.discover_variance_classes(without_data_fields, dependency, env);
                    }
                }
                InferenceState::Unresolved
            },
            &mut |_, _, _| {},
        );
    }

    fn variance_fixpoint(
        &self,
        without_data_fields: Option<&Class>,
        env: &mut VarianceEnv,
        phase: VariancePhase,
    ) {
        loop {
            let mut next = VarianceEnv::with_capacity(env.len());
            for (cls, prior) in env.iter() {
                let mut updated = prior.clone();
                if !prior.is_empty() {
                    let mut on_edge = |dependency: &Class, arg: &Quantified| {
                        let current = self.get_class_tparams(dependency).map(|p| &**p);
                        Self::edge_variance(env, dependency, current, arg, phase)
                    };
                    self.on_class(
                        VarianceMode::Infer,
                        without_data_fields,
                        cls,
                        &mut on_edge,
                        &mut |q, state, _| {
                            if let Some(entry) = updated.get_mut(q) {
                                *entry = entry.merge(state);
                            }
                        },
                    );
                }
                next.insert(cls.dupe(), updated);
            }
            if next == *env {
                break;
            }
            *env = next;
        }
    }

    fn edge_variance(
        env: &VarianceEnv,
        class: &Class,
        tparams: Option<&TParams>,
        arg: &Quantified,
        phase: VariancePhase,
    ) -> InferenceState {
        let inferred = env.get(class);
        let variance = |param: &Quantified| {
            // Declared coefficients are fixed; only inferred parameters have fixpoint entries.
            let state = match InferenceState::from_quantified(param) {
                InferenceState::Unresolved => inferred
                    .and_then(|params| params.get(param).copied())
                    .unwrap_or(InferenceState::Unresolved),
                declared => declared,
            };
            match phase {
                VariancePhase::Structural => state,
                VariancePhase::Nominal => InferenceState::Grounded(
                    state.direction().unwrap_or(DirectionalVariance::Invariant),
                ),
            }
        };
        // Declarations attached to a type application can be stale after incremental edits.
        let Some(tparams) = tparams else {
            return variance(arg);
        };
        let Some(current) = tparams.iter().find(|param| *param == arg) else {
            return variance(arg);
        };
        // The public map orders all arguments with the same name together. Conflicting
        // completed directions in such a group must use invariant comparison.
        tparams
            .iter()
            .filter(|param| param.name() == current.name())
            .map(variance)
            .fold(InferenceState::Unresolved, InferenceState::merge)
    }

    /// Fully specified classes do not need to visit their fields or bases.
    pub fn compute_variance(&self, class: &Class) -> VarianceMap {
        let tparams = self.get_class_tparams(class).map(|p| &**p);
        let initial = initial_inference_map(tparams);
        let env = if initial.is_empty() {
            VarianceEnv::new()
        } else {
            self.infer_variance(None, class, initial)
        };
        let inferred = env.get(class);
        let mut result = SmallMap::new();
        for param in tparams.into_iter().flat_map(TParams::iter) {
            let variance = inferred
                .and_then(|params| params.get(param).copied())
                .unwrap_or_else(|| InferenceState::from_quantified(param))
                .effective();
            let entry = result.entry(param.name().clone()).or_insert(variance);
            if *entry != variance {
                *entry = Variance::Invariant;
            }
        }
        VarianceMap(result)
    }

    fn variance_requirements(
        &self,
        without_data_fields: Option<&Class>,
        class: &Class,
        tparams: &TParams,
        coefficients: &VarianceEnv,
    ) -> SmallMap<Quantified, VarianceRequirement> {
        // Only inferred coefficients participate in the fixpoint. Read usage requirements once
        // against its final result so provisional directions do not become diagnostic evidence.
        let mut required: SmallMap<_, _> = tparams
            .iter()
            .map(|param| {
                (
                    param.clone(),
                    VarianceRequirement {
                        variance: Variance::Bivariant,
                        declared: declared_variance(param),
                        covariant: None,
                        contravariant: None,
                        bad_uses: Vec::new(),
                    },
                )
            })
            .collect();
        self.on_class(
            VarianceMode::Infer,
            without_data_fields,
            class,
            &mut |dependency, param| {
                Self::edge_variance(
                    coefficients,
                    dependency,
                    self.get_class_tparams(dependency).map(|p| &**p),
                    param,
                    VariancePhase::Nominal,
                )
            },
            &mut |param, state, source| {
                if let Some(requirement) = required.get_mut(param) {
                    let variance = state.effective();
                    requirement.record(variance, source);
                }
            },
        );
        required
    }

    pub(crate) fn advise_protocol_variance(
        &self,
        class: &Class,
        tparams: &TParams,
        errors: &ErrorCollector,
    ) {
        if !errors.is_active() {
            return;
        }
        let env = self.infer_variance(None, class, initial_inference_map(Some(tparams)));
        let required = self.variance_requirements(None, class, tparams, &env);
        for param in tparams.iter().filter(|p| {
            p.kind() == QuantifiedKind::TypeVar && p.variance() == PreInferenceVariance::Invariant
        }) {
            let requirement = required
                .get(param)
                .expect("the readout includes every root parameter");
            let suggested = match requirement.variance {
                Variance::Invariant => continue,
                Variance::Bivariant => Variance::Covariant,
                variance => variance,
            };
            let name = param.name();
            let class_name = class.name(self);
            let mut error = errors.error_builder(
                class.range(self), ErrorKind::VarianceMismatch,
                format!("Type variable `{name}` in class `{class_name}` is declared as invariant, but could be {suggested} based on its usage"),
            );
            for witness in requirement.witnesses() {
                let (range, subject) = self.variance_witness(class, &witness.source);
                let detail = format!(
                    "{subject} uses this type variable in {} position",
                    witness.variance
                );
                if let Some(range) = range {
                    error = error.with_annotation(range, detail.clone());
                }
                error = error.with_detail(detail);
            }
            error.emit();
        }
    }

    /// Check a class for variance violations.
    ///
    /// Checking behavior:
    /// - Base classes: DEEP checking (recurse into all nested generics)
    /// - Methods: SHALLOW checking (see `check_annotation_variance`)
    /// - Fields: NO checking (mutable fields constrain variance during inference only)
    pub fn check_variance_violations(
        &self,
        class: &Class,
        class_bases: &ClassBases,
        field_map: &SmallMap<Name, &ClassField>,
    ) -> Vec<VarianceViolation> {
        let mut violations = Vec::new();

        // Check base classes deeply using on_type for traversal
        for (base_type, position) in class_bases.iter_with_positions() {
            let range = self
                .variance_source_range(class, VarianceSource::Base(Some(position)))
                .expect("a positioned base has a range");
            let mut on_var = |param: &Quantified, state: InferenceState| {
                if state != InferenceState::Unresolved {
                    check_typevar(
                        param.name(),
                        state.effective(),
                        param.variance(),
                        range,
                        &mut violations,
                    );
                }
            };
            let mut on_edge =
                |_: &Class, param: &Quantified| InferenceState::from_quantified(param);
            self.on_type(
                VarianceMode::Validate(class),
                VariancePath::grounded(DirectionalVariance::Covariant),
                &base_type.clone().to_type(),
                &mut on_edge,
                &mut on_var,
            );
        }

        // Check methods shallowly
        for (name, field) in field_map.iter() {
            if name == &dunder::INIT || name == &dunder::NEW {
                continue;
            }
            let (ty, _, _) = field.for_variance_inference();
            if ty.is_toplevel_callable() {
                let range = self
                    .variance_source_range(class, VarianceSource::Method(Cow::Borrowed(name), None))
                    .unwrap_or_else(|| class.range(self));
                self.check_method_shallow(ty, range, &mut violations);
            }
        }

        violations
    }

    /// The `def`-name range of `metadata`'s function.
    /// Current-module only: variance checks a class's own fields, so `def_index` is always
    /// local — we don't resolve cross-module `FuncDefId`s.
    fn variance_source_range(
        &self,
        class: &Class,
        source: VarianceSource<'_>,
    ) -> Option<TextRange> {
        match source {
            VarianceSource::Base(position) => position.map(|i| self.class_base_range(class, i)),
            VarianceSource::Method(name, metadata) => metadata
                .and_then(|id| self.bindings().function_def_range(id.def_index))
                .or_else(|| {
                    self.get_class_fields(class)
                        .and_then(|fields| fields.field_decl_range(&name))
                }),
            VarianceSource::DataField(name) => self
                .get_class_fields(class)
                .and_then(|fields| fields.field_decl_range(&name)),
        }
    }

    fn func_def_range(&self, metadata: &FuncMetadata) -> Option<TextRange> {
        let func_id = metadata.kind.as_func_def_id()?;
        self.bindings().function_def_range(func_id.def_index)
    }

    /// Check a method's signatures for variance violations (shallow: see
    /// `check_annotation_variance`).
    ///
    /// Each overload arm is reported at its own `def` range, taken from that arm's
    /// own metadata — not the merged group metadata, which points at the
    /// implementation or first overload — so the error lands on the offending
    /// overload. Other callable shapes report at `field_range`.
    fn check_method_shallow(
        &self,
        ty: &Type,
        field_range: TextRange,
        violations: &mut Vec<VarianceViolation>,
    ) {
        // As in `on_method_impl`, a callable without function metadata is treated as a method.
        for signature in ty.toplevel_callable_views() {
            let range = signature
                .metadata
                .and_then(|metadata| self.func_def_range(metadata))
                .unwrap_or(field_range);
            self.check_callable_variance(
                signature.callable,
                SignatureContext::Member.skips_receiver(&signature),
                range,
                violations,
            );
        }
    }

    /// Check a single callable signature for variance violations at `range`.
    /// The return type is a covariant position; parameters are contravariant.
    /// Like inference, this skips the receiver, which is bound by dispatch.
    fn check_callable_variance(
        &self,
        callable: &Callable,
        skip_receiver: bool,
        range: TextRange,
        violations: &mut Vec<VarianceViolation>,
    ) {
        self.check_annotation_variance(&callable.ret, Variance::Covariant, range, violations);
        let skip = usize::from(skip_receiver);
        match &callable.params {
            Params::List(param_list) | Params::Partial(param_list) => {
                for param in param_list.items().iter().skip(skip) {
                    self.check_annotation_variance(
                        param.as_type(),
                        Variance::Contravariant,
                        range,
                        violations,
                    );
                }
            }
            Params::ParamSpec(prefix, param_spec) => {
                for ty in prefix.iter().skip(skip).map(|p| p.ty()).chain([param_spec]) {
                    self.check_annotation_variance(ty, Variance::Contravariant, range, violations);
                }
            }
            Params::Ellipsis | Params::Materialization => {}
        }
    }

    /// Check a parameter or return annotation that appears at `position`.
    ///
    /// The check is shallow: a TypeVar or ParamSpec is checked when it fills the entire
    /// position. A ParamSpec is also checked when it is a direct argument of the
    /// annotation's top-level callable or class. A TypeVarTuple is checked when it is
    /// unpacked directly into `*args` or the annotation's top-level tuple.
    fn check_annotation_variance(
        &self,
        ty: &Type,
        position: Variance,
        range: TextRange,
        violations: &mut Vec<VarianceViolation>,
    ) {
        match ty {
            Type::Quantified(q) => {
                check_typevar(q.name(), position, q.variance(), range, violations);
            }
            Type::Unpack(inner, _) => {
                self.check_annotation_variance(inner, position, range, violations);
            }
            Type::Tuple(Tuple::Unpacked(parts))
                if let (_, Type::Quantified(q), _) = parts.parts() =>
            {
                check_typevar(q.name(), position, q.variance(), range, violations);
            }
            Type::ClassType(cls) => {
                let variances = self
                    .type_order()
                    .get_variance_from_class(cls.class_object());
                for (param, targ) in cls.targs().iter_paired() {
                    let q = match targ {
                        Type::Quantified(q) => q,
                        Type::Concatenate(_, t) if let Type::Quantified(q) = &**t => q,
                        _ => continue,
                    };
                    if q.is_param_spec() {
                        check_typevar(
                            q.name(),
                            position.compose(variances.get(param.name())),
                            q.variance(),
                            range,
                            violations,
                        )
                    }
                }
            }
            _ => {
                // A callable's parameters are contravariant, so a ParamSpec that supplies
                // them sits in the inverse of the callable's position.
                for (callable, _) in ty.toplevel_callable_signatures() {
                    if let Params::ParamSpec(_, Type::Quantified(q)) = &callable.params {
                        check_typevar(q.name(), position.inv(), q.variance(), range, violations);
                    }
                }
            }
        }
    }

    fn variance_witness(
        &self,
        class: &Class,
        source: &VarianceSource<'_>,
    ) -> (Option<TextRange>, String) {
        let field_range = |name: &Name| {
            self.get_class_fields(class)
                .and_then(|fields| fields.field_decl_range(name))
        };
        match source {
            VarianceSource::Base(position) => (
                position.map(|i| self.class_base_range(class, i)),
                "Base class".to_owned(),
            ),
            VarianceSource::Method(name, metadata) => (
                metadata
                    .as_deref()
                    .filter(|func| func.cls.as_ref() == Some(class))
                    .and_then(|func| self.bindings().function_def_range(func.def_index))
                    .or_else(|| field_range(name)),
                format!("Member `{name}`"),
            ),
            VarianceSource::DataField(name) => (field_range(name), format!("Data field `{name}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use pyrefly_python::module_name::ModuleName;
    use pyrefly_types::quantified::AnchorIndex;
    use pyrefly_types::quantified::QuantifiedAnchor;
    use pyrefly_types::quantified::QuantifiedIdentity;
    use pyrefly_types::quantified::QuantifiedOrigin;

    use super::*;

    fn requirement(declared: Variance) -> VarianceRequirement {
        VarianceRequirement {
            variance: Variance::Bivariant,
            declared: Some(declared),
            covariant: None,
            contravariant: None,
            bad_uses: Vec::new(),
        }
    }

    #[test]
    fn bad_uses_follow_the_root_declaration() {
        // A covariant declaration contradicted by a contravariant use is a bad use.
        let mut covariant = requirement(Variance::Covariant);
        covariant.record(Variance::Contravariant, VarianceSource::Base(Some(0)));
        assert_eq!(covariant.bad_uses.len(), 1);
        assert_eq!(covariant.bad_uses[0].variance, Variance::Contravariant);

        // An invariant declaration admits every direction, so nothing contradicts it.
        let mut invariant = requirement(Variance::Invariant);
        invariant.record(Variance::Covariant, VarianceSource::Base(Some(0)));
        assert!(invariant.bad_uses.is_empty());

        // Repeated mentions of one member coalesce into a single reported site.
        let mut repeated = requirement(Variance::Covariant);
        repeated.record(Variance::Contravariant, VarianceSource::Base(Some(0)));
        repeated.record(Variance::Invariant, VarianceSource::Base(Some(0)));
        assert_eq!(repeated.bad_uses.len(), 1);
        assert_eq!(repeated.bad_uses[0].variance, Variance::Invariant);

        // Distinct sites stay separate so each can be suppressed on its own.
        let mut distinct = requirement(Variance::Covariant);
        distinct.record(Variance::Contravariant, VarianceSource::Base(Some(0)));
        distinct.record(Variance::Contravariant, VarianceSource::Base(Some(1)));
        assert_eq!(distinct.bad_uses.len(), 2);
    }

    /// A `Quantified` compares by identity alone, so an occurrence carrying different
    /// inline variance reaches the root's entry. Classification must follow the snapshot
    /// taken from the class's type parameter list, not the occurrence that arrived.
    #[test]
    fn stale_occurrence_variance_does_not_classify() {
        let identity = QuantifiedIdentity {
            module: ModuleName::from_str("test"),
            anchor: AnchorIndex::first(QuantifiedAnchor::None),
            origin: QuantifiedOrigin::Pep695,
        };
        let param = |variance| {
            Quantified::type_var(
                Name::new_static("T"),
                identity.clone(),
                None,
                Restriction::Unrestricted,
                variance,
            )
        };
        let root = param(PreInferenceVariance::Covariant);
        let occurrence = param(PreInferenceVariance::Invariant);
        assert_eq!(root, occurrence, "identity alone decides equality");

        let mut required = SmallMap::new();
        required.insert(
            root.clone(),
            VarianceRequirement {
                variance: Variance::Bivariant,
                declared: declared_variance(&root),
                covariant: None,
                contravariant: None,
                bad_uses: Vec::new(),
            },
        );
        let entry = required
            .get_mut(&occurrence)
            .expect("the occurrence reaches the root entry");
        entry.record(Variance::Contravariant, VarianceSource::Base(Some(0)));
        assert_eq!(
            entry.bad_uses.len(),
            1,
            "the covariant root is contradicted even though the occurrence reads invariant"
        );
    }

    #[test]
    fn variance_direction_operations_are_closed() {
        let directions = [
            Variance::Covariant,
            Variance::Contravariant,
            Variance::Invariant,
        ];
        for left in directions {
            for right in directions {
                let joined = left.union(right);
                assert_eq!(
                    Variance::from(DirectionalVariance::from_direction(joined)),
                    joined
                );
                let composed = left.compose(right);
                assert_eq!(
                    Variance::from(DirectionalVariance::from_direction(composed)),
                    composed
                );
            }
        }
    }
}
