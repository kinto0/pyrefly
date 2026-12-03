/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::iter;

use pyrefly_python::dunder;
use pyrefly_types::callable::Callable;
use pyrefly_types::callable::Param;
use pyrefly_types::callable::ParamList;
use pyrefly_types::callable::Required;
use pyrefly_types::class::Class;
use pyrefly_types::function::FuncMetadata;
use pyrefly_types::function::Function;
use pyrefly_types::types::Type;
use ruff_python_ast::name::Name;
use starlark_map::small_map::SmallMap;

use crate::alt::answers::LookupAnswer;
use crate::alt::answers_solver::AnswersSolver;
use crate::alt::types::class_metadata::ClassSynthesizedField;
use crate::alt::types::class_metadata::ClassSynthesizedFields;

const META: Name = Name::new_static("Meta");
const MODEL: Name = Name::new_static("model");
const CREATE: Name = Name::new_static("create");
const BUILD: Name = Name::new_static("build");
const CREATE_BATCH: Name = Name::new_static("create_batch");
const BUILD_BATCH: Name = Name::new_static("build_batch");

impl<'ctx, 'answer, Ans: LookupAnswer> AnswersSolver<'ctx, 'answer, Ans> {
    /// Synthesize `create`, `build`, `create_batch`, `build_batch`, and
    /// `__new__` on factory-boy `DjangoModelFactory` subclasses, returning the
    /// model type from `class Meta: model = X`.
    pub fn get_factory_boy_synthesized_fields(
        &self,
        cls: &Class,
    ) -> Option<ClassSynthesizedFields> {
        let metadata = self.get_metadata_for_class(cls);
        if !metadata.is_factory_boy_factory() {
            return None;
        }
        let model_type = self.get_factory_model_type(cls)?;
        let list_model_type = self
            .heap
            .mk_class_type(self.stdlib.list(model_type.clone()));

        let mut fields = SmallMap::new();
        fields.insert(
            CREATE,
            self.factory_method(cls, &CREATE, vec![], model_type.clone()),
        );
        fields.insert(
            BUILD,
            self.factory_method(cls, &BUILD, vec![], model_type.clone()),
        );
        fields.insert(
            dunder::NEW,
            self.factory_method(
                cls,
                &dunder::NEW,
                vec![Param::Pos(
                    Name::new_static("cls"),
                    self.heap.mk_type_of(self.instantiate(cls)),
                    Required::Required,
                )],
                model_type,
            ),
        );
        let size_param = Param::Pos(
            Name::new_static("size"),
            self.heap.mk_class_type(self.stdlib.int().clone()),
            Required::Required,
        );
        fields.insert(
            CREATE_BATCH,
            self.factory_method(
                cls,
                &CREATE_BATCH,
                vec![size_param.clone()],
                list_model_type.clone(),
            ),
        );
        fields.insert(
            BUILD_BATCH,
            self.factory_method(cls, &BUILD_BATCH, vec![size_param], list_model_type),
        );

        Some(ClassSynthesizedFields::new(fields))
    }

    /// The types of the positional arguments that factory-boy passes to a function wrapped by
    /// `decorator` in the body of the factory `cls`, or `None` if `decorator` is not one of
    /// the `factory.helpers` declaration decorators. None of them passes the factory, so
    /// the wrapped function has no implicit receiver.
    pub fn factory_boy_declaration_param_types(
        &self,
        cls: &Class,
        decorator: &Type,
    ) -> Option<Vec<Type>> {
        let kind = &decorator.toplevel_func_metadata()?.kind;
        if kind.module_name().as_str() != "factory.helpers"
            || !self.get_metadata_for_class(cls).is_factory_boy_factory()
        {
            return None;
        }
        // Attribute declarations receive a `factory.builder.Resolver`, whose attributes are the
        // factory's declarations and call-time overrides rather than those of the model.
        let resolver = self.heap.mk_any_implicit();
        let int = self.heap.mk_class_type(self.stdlib.int().clone());
        Some(match kind.function_name().as_str() {
            "post_generation" => {
                // factory_boy merges `Meta` options down the MRO. A factory inherits `model` from
                // the nearest ancestor whose `Meta` sets it, even when the factory has its own
                // `Meta` for other options, such as `django_get_or_create`.
                let mro = self.get_mro_for_class(cls);
                let bases = mro.ancestors_no_object().iter().map(|x| x.class_object());
                let model = iter::once(cls)
                    .chain(bases)
                    .find_map(|x| self.get_factory_model_type(x))
                    .unwrap_or(resolver);
                vec![model, self.heap.mk_class_type(self.stdlib.bool().clone())]
            }
            "lazy_attribute" => vec![resolver],
            "lazy_attribute_sequence" => vec![resolver, int],
            "container_attribute" => {
                vec![resolver.clone(), self.heap.mk_unbounded_tuple(resolver)]
            }
            "sequence" => vec![int],
            "iterator" => Vec::new(),
            _ => return None,
        })
    }

    /// Extract the model type from `class Meta: model = X` defined directly on this class.
    fn get_factory_model_type(&self, cls: &Class) -> Option<Type> {
        // Factories that inherit `Meta` without overriding it get the parent's
        // synthesized methods via MRO, so we skip synthesis here.
        let meta_field = self.get_non_synthesized_field_from_current_class_only(cls, &META)?;
        let meta_class = match meta_field.ty() {
            Type::ClassDef(cls) => cls,
            _ => return None,
        };
        let model_field = self.get_class_member(&meta_class, &MODEL)?;
        // `model = User` assigns the class object, so the type is ClassDef(User).
        // Convert to the instance type.
        match model_field.ty() {
            Type::ClassDef(class) => Some(self.instantiate(&class)),
            _ => None,
        }
    }

    /// Synthesize a factory method (`create`/`build`/... classmethods or the
    /// static `__new__`) with the given leading params, plus `**kwargs: Any`.
    fn factory_method(
        &self,
        cls: &Class,
        name: &Name,
        mut params: Vec<Param>,
        ret_type: Type,
    ) -> ClassSynthesizedField {
        params.push(Param::Kwargs(None, self.heap.mk_any_implicit()));
        ClassSynthesizedField::new_classvar(self.heap.mk_function(Function {
            signature: Callable::list(ParamList::new(params), ret_type),
            metadata: FuncMetadata::method(self, cls, name.clone()),
        }))
    }
}
