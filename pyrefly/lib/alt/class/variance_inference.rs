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
use starlark_map::small_set::SmallSet;

use crate::alt::answers::LookupAnswer;
use crate::alt::answers_solver::AnswersSolver;
use crate::alt::class::class_field::ClassBodyJoin;
use crate::alt::class::class_field::ClassField;
use crate::alt::class::class_field::ClassFieldVariance;
use crate::binding::binding::KeyClassField;
use crate::config::error_kind::ErrorKind;
use crate::error::collector::ErrorCollector;
use crate::types::callable::Params;
use crate::types::class::Class;
use crate::types::env::TypeEnv;
use crate::types::function::FuncDefId;
use crate::types::known_class::KnownClass;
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
    /// member. Each entry is reported at its own range so it can be suppressed
    /// independently of the others. Only an explicitly covariant or contravariant
    /// declaration collects these: an invariant one admits every direction, and an
    /// undeclared parameter is inferred rather than checked.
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
enum VariancePhase {
    Structural,
    Nominal,
}

/// The direction in which a data field uses its type: covariant when it cannot be written
/// through the class's public interface, and invariant otherwise.
fn data_field_path(name: &Name, field: &ClassField, read_only: bool) -> VariancePath {
    let private = name.starts_with('_') && !name.ends_with("__");
    VariancePath::grounded(if private || read_only || field.is_final() {
        DirectionalVariance::Covariant
    } else {
        DirectionalVariance::Invariant
    })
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

fn is_plain_object(ty: &Type) -> bool {
    matches!(ty, Type::ClassType(cls)
        if cls.is(KnownClass::Object)
            && cls.targs().is_empty()
            && !cls.has_instance_specialization())
}

impl<Ans: LookupAnswer> AnswersSolver<'_, '_, Ans> {
    /// Visit just the union members that can contribute to its type. Absorption uses only
    /// facts independent of the variance fixpoint and never uses gradual assignability.
    fn variance_union_members<'a>(&'a self, members: &'a [Type]) -> impl Iterator<Item = &'a Type> {
        let object = members.iter().position(is_plain_object);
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
                            && self.variance_absorbs(other, member)
                            // Keep the first of two mutually absorbing arms.
                            && (i < index || !self.variance_absorbs(member, other))
                    });
                (!absorbed).then_some(member)
            })
    }

    fn variance_absorbs(&self, absorber: &Type, member: &Type) -> bool {
        if is_plain_object(absorber) || member.is_never() {
            return true;
        }
        match (absorber, member) {
            (Type::ClassType(absorber_class), Type::Quantified(q)) if q.is_type_var() => {
                let absorbs_bound = |bound: &Type| match bound {
                    Type::ClassType(bound_class) => {
                        (!absorber_class.class_object().has_tparams(self)
                            || !bound_class.class_object().has_tparams(self))
                            && self.variance_absorbs(absorber, bound)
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
                // Structural fields and effective bases are not proved by nominal arguments or MRO.
                if absorber.has_instance_specialization() || member.has_instance_specialization() {
                    return false;
                }
                let target = absorber.class_object();
                let target_metadata = self.get_metadata_for_class(target);
                if target_metadata.is_protocol() || target_metadata.is_typed_dict() {
                    return false;
                }
                if target == member.class_object() {
                    let Some(tparams) = self.get_class_tparams(target) else {
                        return absorber.targs().is_empty() && member.targs().is_empty();
                    };
                    absorber.targs().len() == member.targs().len()
                        && tparams.len() == absorber.targs().len()
                        // Stored applications can come from earlier incremental answers. Match
                        // the current declarations, including variance, which equality omits.
                        && tparams
                            .iter()
                            .zip(absorber.tparams().iter())
                            .zip(member.tparams().iter())
                            .all(|((param, want), got)| {
                                param == want
                                    && param == got
                                    && param.variance() == want.variance()
                                    && param.variance() == got.variance()
                                    && param.kind() == want.kind()
                                    && param.kind() == got.kind()
                                    && param.name() == want.name()
                                    && param.name() == got.name()
                            })
                        && tparams
                            .iter()
                            .zip(absorber.targs().as_slice())
                            .zip(member.targs().as_slice())
                            .all(|((param, want), got)| {
                                got == want
                                    || (param.is_type_var()
                                        && declared_variance(param) == Some(Variance::Covariant)
                                        && tparams
                                            .iter()
                                            .filter(|p| p.name() == param.name())
                                            .count()
                                            == 1
                                        && self.variance_absorbs(want, got))
                            })
                } else {
                    if target.has_tparams(self) {
                        return false;
                    }
                    let member_metadata = self.get_metadata_for_class(member.class_object());
                    !member_metadata.is_protocol()
                        && !member_metadata.is_typed_dict()
                        && self.has_superclass(member.class_object(), target)
                }
            }
            _ => false,
        }
    }

    fn on_tuple(
        &self,
        tuple: &Tuple,
        path: VariancePath,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        match tuple {
            Tuple::Concrete(concrete_types) => {
                for ty in concrete_types {
                    self.on_type(path, ty, on_edge, on_var);
                }
            }
            Tuple::Unbounded(unbounded_ty) => {
                self.on_type(path, unbounded_ty, on_edge, on_var);
            }
            Tuple::Unpacked(boxed_parts) => {
                let (before, middle, after) = boxed_parts.parts();
                for ty in before {
                    self.on_type(path, ty, on_edge, on_var);
                }
                self.on_type(path, middle, on_edge, on_var);
                for ty in after {
                    self.on_type(path, ty, on_edge, on_var);
                }
            }
        }
    }

    fn on_int(
        &self,
        dim: &Int,
        path: VariancePath,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        match dim {
            Int::Literal(_) | Int::Int => {}
            Int::Symbolic(ty) => {
                self.on_type(
                    path.compose_direction(DirectionalVariance::Invariant),
                    ty,
                    on_edge,
                    on_var,
                );
            }
            Int::Abs(value) => self.on_int(value, path, on_edge, on_var),
            Int::Add(left, right)
            | Int::Sub(left, right)
            | Int::Mul(left, right)
            | Int::FloorDiv(left, right)
            | Int::Pow(left, right) => {
                self.on_int(left, path, on_edge, on_var);
                self.on_int(right, path, on_edge, on_var);
            }
        }
    }

    fn on_type(
        &self,
        path: VariancePath,
        typ: &Type,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState),
    ) {
        let mut is_callable = false;
        for signature in typ.toplevel_callable_views() {
            self.on_callable(path, &signature, SignatureContext::Value, on_edge, on_var);
            is_callable = true;
        }
        if is_callable {
            return;
        }

        match typ {
            Type::Type(t) => {
                self.on_type(path, t, on_edge, on_var);
            }
            Type::ClassType(class) => {
                for (param, ty) in class.targs().iter_paired() {
                    let variance = on_edge(class.class_object(), param);
                    self.on_type(path.compose(variance), ty, on_edge, on_var);
                }
            }
            Type::Quantified(q) => on_var(q, path.into_state()),
            Type::Union(f) => {
                for ty in self.variance_union_members(&f.members) {
                    self.on_type(path, ty, on_edge, on_var);
                }
            }
            Type::DataFrame(schema) => {
                self.on_type(path, &schema.underlying_type(), on_edge, on_var);
            }
            Type::Series(schema) => {
                self.on_type(path, &schema.underlying_type(), on_edge, on_var);
            }
            Type::Tuple(t) => {
                self.on_tuple(t, path, on_edge, on_var);
            }
            Type::Concatenate(prefix, inner) => {
                for param in prefix {
                    self.on_type(path, param.ty(), on_edge, on_var);
                }
                self.on_type(path, inner, on_edge, on_var);
            }
            Type::ParamSpecValue(params) => {
                for param in params.items() {
                    self.on_type(path, param.as_type(), on_edge, on_var);
                }
            }
            Type::Unpack(inner, _) => {
                self.on_type(path, inner, on_edge, on_var);
            }
            Type::Int(dim) => {
                // Symbolic integer expressions contain types, all invariant.
                self.on_int(dim, path, on_edge, on_var);
            }
            // Self and opaque forms, including recursive alias references, add no evidence.
            _ => {}
        }
    }

    fn on_callable(
        &self,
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
        self.on_type(path, &callable.ret, on_edge, on_var);

        // Walk parameters contravariantly. Receiver-bound methods skip their first parameter
        // because lookup either binds it from dynamic dispatch or requantifies it for class access.
        match &callable.params {
            Params::List(param_list) | Params::Partial(param_list) => {
                for param in param_list.items().iter().skip(usize::from(skip_receiver)) {
                    self.on_type(path.invert(), param.as_type(), on_edge, on_var);
                }
            }
            Params::Ellipsis | Params::Materialization => {
                // Unknown params
            }
            Params::ParamSpec(prefix, param_spec) => {
                for p in prefix.iter().skip(usize::from(skip_receiver)) {
                    self.on_type(path.invert(), p.ty(), on_edge, on_var);
                }
                self.on_type(path.invert(), param_spec, on_edge, on_var);
            }
        }
    }

    fn on_member(
        &self,
        ty: &Type,
        member: (&Name, bool),
        context: SignatureContext,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState, VarianceSource<'_>),
    ) {
        if let Type::Union(union) = ty {
            if member.1 {
                for arm in self.variance_union_members(&union.members) {
                    self.on_member(arm, member, SignatureContext::UnionArm, on_edge, on_var);
                }
            } else {
                // Do not let an omitted data arm absorb a callable before classifying it.
                for arm in &union.members {
                    self.on_member(arm, member, SignatureContext::UnionArm, on_edge, on_var);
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
            self.on_member(&getter, member, SignatureContext::Member, on_edge, on_var);
        }
    }

    fn on_class(
        &self,
        without_data_fields: Option<&Class>,
        class: &Class,
        on_edge: &mut impl FnMut(&Class, &Quantified) -> InferenceState,
        on_var: &mut dyn FnMut(&Quantified, InferenceState, VarianceSource<'_>),
    ) {
        for (base_type, position) in self
            .get_base_types_for_class(class)
            .iter_all_with_positions()
        {
            // A base contributes only the variance of its own parameters, so start
            // with the composition identity rather than adding a positional direction.
            self.on_type(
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
                    self.on_type(
                        data_field_path(name, field, read_only),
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
            without_data_fields,
            class,
            &mut self.nominal_edge(coefficients),
            &mut |param, state, source| {
                if let Some(requirement) = required.get_mut(param) {
                    requirement.record(state.effective(), source);
                }
            },
        );
        required
    }

    /// A class's argument directions once the coefficients are complete.
    fn nominal_edge<'s>(
        &'s self,
        coefficients: &'s VarianceEnv,
    ) -> impl FnMut(&Class, &Quantified) -> InferenceState + 's {
        move |dependency, param| {
            Self::edge_variance(
                coefficients,
                dependency,
                self.get_class_tparams(dependency).map(|p| &**p),
                param,
                VariancePhase::Nominal,
            )
        }
    }

    /// Compare declared variance to the same structural requirements used by inference.
    pub(crate) fn check_variance_for_class(&self, class: &Class, errors: &ErrorCollector) {
        let Some(tparams) = self
            .get_class_tparams(class)
            .filter(|params| !params.is_empty())
        else {
            return;
        };
        if !errors.is_active() {
            return;
        }
        let protocol = self.get_metadata_for_class(class).is_protocol()
            && tparams.iter().any(|param| {
                param.kind() == QuantifiedKind::TypeVar && declared_variance(param).is_some()
            });
        let incompatible = |declared: Variance, required| declared.union(required) != declared;
        if !protocol
            && !tparams.iter().any(|q| {
                matches!(
                    declared_variance(q),
                    Some(Variance::Covariant | Variance::Contravariant)
                )
            })
        {
            return;
        }

        let seed = initial_inference_map(Some(tparams));
        let env = self.infer_variance(None, class, seed.clone());
        let required = self.variance_requirements(None, class, tparams, &env);
        let invalid: Vec<_> = tparams
            .iter()
            .enumerate()
            .filter_map(|(idx, param)| {
                let requirement = required
                    .get(param)
                    .expect("the readout includes every root parameter");
                let variance = requirement.variance;
                // Decide from the snapshot the collection classified against, so the
                // verdict and the recorded uses cannot disagree.
                let declared = requirement.declared;
                let invalid = declared.is_some_and(|declared| incompatible(declared, variance));
                // This is a protocol advice convention, not a constraint on the parameter.
                let suggested = match variance {
                    Variance::Bivariant => Variance::Covariant,
                    variance => variance,
                };
                let advice = protocol
                    && param.kind() == QuantifiedKind::TypeVar
                    && declared.is_some_and(|declared| declared != suggested);
                (invalid || advice).then_some((idx, param, declared, suggested, invalid))
            })
            .collect();
        if invalid.is_empty() {
            return;
        }

        // Removing data arms can uncover callable dependencies that were absent from the full
        // walk. Rediscover and solve the retained surface even when the root coefficients are fixed.
        let without_fields = invalid
            .iter()
            .any(|(_, _, _, _, invalid)| *invalid)
            .then(|| {
                let selection = Some(class);
                let env = self.infer_variance(selection, class, seed);
                self.variance_requirements(selection, class, tparams, &env)
            });

        for (idx, param, declared, suggested, invalid) in invalid {
            let full = required
                .get(param)
                .expect("the readout includes every root parameter");
            let (kind, witnesses) = if !invalid {
                (ErrorKind::VarianceMismatch, full)
            } else if let Some(reduced) = &without_fields {
                let reduced = reduced
                    .get(param)
                    .expect("the reduced readout has the same root parameters");
                if reduced
                    .declared
                    .is_some_and(|declared| incompatible(declared, reduced.variance))
                {
                    (ErrorKind::InvalidVariance, reduced)
                } else {
                    (ErrorKind::InvalidVarianceDataField, full)
                }
            } else {
                (ErrorKind::InvalidVariance, full)
            };
            let name = param.name();
            let name = if tparams.iter().filter(|p| p.name() == name).nth(1).is_some() {
                format!("`{name}` (parameter {})", idx + 1)
            } else {
                format!("`{name}`")
            };
            let class_name = class.name(self);
            let declared = declared.expect("variance diagnostics check an explicit declaration");
            if invalid {
                // Report every contradicting use at its own range so that suppressing one
                // offending site leaves the others reported.
                assert!(
                    !witnesses.bad_uses.is_empty(),
                    "an invalid aggregate has at least one contradicting use"
                );
                let mut reported: SmallSet<TextRange> = SmallSet::new();
                for witness in &witnesses.bad_uses {
                    let (range, subject) = self.variance_witness(class, &witness.source);
                    let sites = match &witness.source {
                        // Root data fields are omitted from the reduced readout, so their
                        // source witnesses always belong to the full coefficients.
                        VarianceSource::DataField(field) => self.data_field_sites(
                            class,
                            field,
                            param,
                            declared,
                            &env,
                            witness.variance,
                        ),
                        VarianceSource::Base(_) | VarianceSource::Method(..) => None,
                    };
                    // Synthetic members have no source range; ordinary sites need no allocation.
                    let fallback = [(range.unwrap_or_else(|| class.range(self)), witness.variance)];
                    for &(range, variance) in sites.as_deref().unwrap_or(&fallback) {
                        if !reported.insert(range) {
                            continue;
                        }
                        errors
                            .error_builder(
                                range,
                                kind,
                                format!(
                                    "Type variable {name} in class `{class_name}` is declared {declared}, but is used in {variance} position",
                                ),
                            )
                            .with_detail(format!(
                                "{subject} uses this type variable in {variance} position",
                            ))
                            .emit();
                    }
                }
                continue;
            }
            let message = format!(
                "Type variable {name} in class `{class_name}` is declared as {declared}, but could be {suggested} based on its usage"
            );
            let mut error = errors.error_builder(class.range(self), kind, message);
            for witness in witnesses.witnesses() {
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

    /// Where a data field that joins class-body definitions contradicts `declared`: each owned
    /// definition supplying a contradicting arm of the field's type, or the join's start when
    /// the join cannot be attributed. `None` when the field is not such a join.
    fn data_field_sites(
        &self,
        class: &Class,
        name: &Name,
        param: &Quantified,
        declared: Variance,
        coefficients: &VarianceEnv,
        variance: Variance,
    ) -> Option<Vec<(TextRange, Variance)>> {
        let field = self.get_from_class(class, &KeyClassField(class.index(), name.clone()))?;
        let ClassFieldVariance::Field { ty, read_only } = field.variance_inference() else {
            return None;
        };
        let definitions = match self.class_body_join(class, name, field)? {
            ClassBodyJoin::Unattributed(start) => return Some(vec![(start, variance)]),
            ClassBodyJoin::Attributed(definitions) => definitions,
        };
        // The readout walks exactly these arms along this path, so the contradicting ones
        // reproduce its bad use.
        let path = data_field_path(name, field, read_only);
        let bad: Vec<_> = self
            .variance_union_members(ty.as_unions())
            .filter_map(|arm| {
                let mut used = Variance::Bivariant;
                self.on_type(
                    path,
                    arm,
                    &mut self.nominal_edge(coefficients),
                    &mut |q, state| {
                        if q == param {
                            used = used.union(state.effective());
                        }
                    },
                );
                (declared.union(used) != declared).then_some((arm, used))
            })
            .collect();
        let sites: Vec<_> = definitions
            .into_iter()
            .filter_map(|(range, supplied)| {
                let used = bad
                    .iter()
                    .filter(|(arm, _)| supplied.contains(arm))
                    .fold(Variance::Bivariant, |used, (_, arm_used)| {
                        used.union(*arm_used)
                    });
                (used != Variance::Bivariant).then_some((range, used))
            })
            .collect();
        assert!(
            !sites.is_empty(),
            "the definitions supply every arm, including the contradicting one"
        );
        Some(sites)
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
                    // A member bound to a function defined under a different name is its
                    // own use site, so anchor it at the member's declaration and let it be
                    // ignored separately from the original `def`. A matching name keeps the
                    // per-overload `def` range, which distinguishes overloads of one member.
                    .filter(|func| func.qname.id() == name.as_ref())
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
    use std::sync::Arc;

    use pyrefly_python::module_name::ModuleName;
    use pyrefly_types::class::ClassType;
    use pyrefly_types::quantified::AnchorIndex;
    use pyrefly_types::quantified::QuantifiedAnchor;
    use pyrefly_types::quantified::QuantifiedIdentity;
    use pyrefly_types::quantified::QuantifiedOrigin;
    use pyrefly_types::typed_dict::AnonymousTypedDictInner;
    use pyrefly_types::typed_dict::TypedDictField;
    use pyrefly_types::types::TArgs;

    use super::*;
    use crate::test::util::get_class;
    use crate::test::util::mk_state;

    #[test]
    fn union_absorption_instance_specialization() {
        let (handle, state) = mk_state("class Parent: ...\nclass Child[T](Parent): ...");
        let parent = get_class("Parent", &handle, &state.reader());
        let child = get_class("Child", &handle, &state.reader());
        state
            .transaction()
            .ad_hoc_solve(&handle, "union_absorption_specialization", |solver| {
                let object = solver.stdlib().object().clone();
                let fields = AnonymousTypedDictInner {
                    fields: vec![(
                        Name::new_static("marker"),
                        TypedDictField {
                            ty: Type::None,
                            required: true,
                            read_only_reason: None,
                        },
                    )],
                };
                let specialized_object = object.clone().with_instance_fields(fields.clone());
                let q = solver
                    .get_class_tparams(&child)
                    .unwrap()
                    .iter()
                    .next()
                    .unwrap()
                    .clone();
                let member = Type::Quantified(Box::new(q));
                let specialized = specialized_object.to_type();
                // A constrained object is not the top type.
                assert!(!solver.variance_absorbs(&specialized, &member));
                assert_eq!(
                    solver
                        .variance_union_members(&[member.clone(), specialized])
                        .count(),
                    2
                );
                assert!(solver.variance_absorbs(&object.clone().to_type(), &member));
                assert!(solver.variance_absorbs(&Type::None, &Type::never()));

                let parent = ClassType::new(parent, TArgs::default());
                let child = solver.as_class_type_unchecked(&child);
                // Nominal MRO does not prove specialization constraints on either operand.
                assert!(!solver.variance_absorbs(
                    &parent.clone().with_instance_fields(fields).to_type(),
                    &child.clone().to_type(),
                ));
                assert!(!solver.variance_absorbs(
                    &parent.to_type(),
                    &child.with_django_base(object).to_type(),
                ));
            })
            .expect("the test module has been solved");
    }

    #[test]
    fn union_absorption_parameter_snapshots() {
        let (handle, state) = mk_state(
            r#"
from typing import Generic, TypeVar
Co = TypeVar("Co", covariant=True)
U = TypeVar("U")
class Data(Generic[Co, U]): ...
"#,
        );
        let class = get_class("Data", &handle, &state.reader());
        state
            .transaction()
            .ad_hoc_solve(&handle, "union_absorption_parameters", |solver| {
                let params = solver.get_class_tparams(&class).unwrap();
                let co = params.iter().next().unwrap().clone();
                let u = params.iter().nth(1).unwrap().clone();
                let object = solver.stdlib().object().clone().to_type();
                let apply = |params: Arc<TParams>, arg| {
                    ClassType::new(class, TArgs::new(params, vec![arg, Type::None])).to_type()
                };
                let want = apply(params.dupe(), object.clone());
                let got = apply(params.dupe(), Type::Quantified(Box::new(co.clone())));
                assert!(solver.variance_absorbs(&want, &got));
                let stale = Quantified::type_var(
                    co.name().clone(),
                    co.identity().clone(),
                    None,
                    Restriction::Unrestricted,
                    PreInferenceVariance::Invariant,
                );
                assert_eq!(co, stale, "equality excludes inline variance");
                let alien = Quantified::type_var(
                    co.name().clone(),
                    QuantifiedIdentity::new(
                        ModuleName::from_str("other"),
                        AnchorIndex::first(QuantifiedAnchor::None),
                        QuantifiedOrigin::Pep695,
                    ),
                    None,
                    Restriction::Unrestricted,
                    PreInferenceVariance::Covariant,
                );
                for snapshot in [
                    TParams::new(vec![u.clone(), co.clone()]),
                    TParams::new(vec![stale, u.clone()]),
                    TParams::new(vec![alien, u]),
                ] {
                    let snapshot = Arc::new(snapshot);
                    // Coefficients require aligned, current parameter declarations.
                    assert!(!solver.variance_absorbs(
                        &want,
                        &apply(snapshot.dupe(), Type::Quantified(Box::new(co.clone())))
                    ));
                    assert!(!solver.variance_absorbs(&apply(snapshot, object.clone()), &got));
                }
            })
            .expect("the test module has been solved");
    }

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
