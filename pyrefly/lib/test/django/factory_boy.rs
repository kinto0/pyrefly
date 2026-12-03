/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use crate::factory_boy_testcase;

factory_boy_testcase!(
    test_create_returns_model,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

    username = "testuser"

user = UserFactory.create()
assert_type(user, User)
"#,
);

factory_boy_testcase!(
    test_build_returns_model,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

user = UserFactory.build()
assert_type(user, User)
"#,
);

factory_boy_testcase!(
    test_create_batch_returns_list,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

users = UserFactory.create_batch(3)
assert_type(users, list[User])
"#,
);

factory_boy_testcase!(
    test_model_attribute_access,
    r#"
from django.db import models
from factory.django import DjangoModelFactory

class Document(models.Model):
    title = models.CharField(max_length=200)

class DocumentFactory(DjangoModelFactory):
    class Meta:
        model = Document

doc = DocumentFactory.create()
title = doc.title
"#,
);

factory_boy_testcase!(
    test_build_batch_returns_list,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

users = UserFactory.build_batch(3)
assert_type(users, list[User])
"#,
);

factory_boy_testcase!(
    test_inherited_meta,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

class AdminFactory(UserFactory):
    pass

admin = AdminFactory.create()
assert_type(admin, User)
"#,
);

factory_boy_testcase!(
    test_no_meta_class,
    r#"
from factory.django import DjangoModelFactory

class BarebonesFactory(DjangoModelFactory):
    pass

obj = BarebonesFactory.create()
"#,
);

factory_boy_testcase!(
    test_meta_without_model,
    r#"
from factory.django import DjangoModelFactory

class IncompleteFactory(DjangoModelFactory):
    class Meta:
        pass

obj = IncompleteFactory.create()
"#,
);

factory_boy_testcase!(
    test_bare_call_returns_model,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

user = UserFactory()
assert_type(user, User)
"#,
);

factory_boy_testcase!(
    test_bare_call_attribute_access,
    r#"
from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

user = UserFactory()
name = user.username
"#,
);

factory_boy_testcase!(
    test_bare_call_on_subclass_returns_model,
    r#"
from typing import assert_type

from django.db import models
from factory.django import DjangoModelFactory

class User(models.Model):
    username = models.CharField(max_length=150)

class UserFactory(DjangoModelFactory):
    class Meta:
        model = User

class AdminUserFactory(UserFactory):
    pass

admin = AdminUserFactory()
assert_type(admin, User)
"#,
);

factory_boy_testcase!(
    test_post_generation_receives_model,
    r#"
from typing import assert_type

import factory
from django.db import models
from factory.django import DjangoModelFactory

class Tag(models.Model):
    name = models.CharField(max_length=10)

class Item(models.Model):
    name = models.CharField(max_length=10)
    tags = models.ManyToManyField(Tag)

class ItemFactory(DjangoModelFactory):
    class Meta:
        model = Item

    name = factory.lazy_attribute(lambda o: "item")

    @factory.post_generation
    def tags(self, create, extracted, **kwargs):
        assert_type(self, Item)
        assert_type(create, bool)
        self.tags.add(Tag())
        assert_type(self.name, str)

    @factory.post_generation
    def annotated(obj: Item, create: bool, extracted: list[Tag] | None, **kwargs: object) -> None:
        assert_type(obj, Item)
"#,
);

factory_boy_testcase!(
    test_post_generation_uses_inherited_model,
    r#"
from typing import assert_type

import factory

class Item:
    name: str

class ItemFactory(factory.Factory):
    class Meta:
        model = Item

class SpecialItemFactory(ItemFactory):
    @factory.post_generation
    def rename(self, create, extracted, **kwargs):
        assert_type(self, Item)
"#,
);

factory_boy_testcase!(
    test_post_generation_without_model,
    r#"
from typing import Any, assert_type

import factory

class BaseFactory(factory.Factory):
    @factory.post_generation
    def hook(self, create, extracted, **kwargs):
        assert_type(self, Any)
        self.anything.goes()
"#,
);

factory_boy_testcase!(
    test_declaration_decorators_do_not_receive_factory,
    r#"
from typing import Any, assert_type

import factory

class User:
    name: str

class UserFactory(factory.Factory):
    class Meta:
        model = User

    class Params:
        is_admin = False

    @factory.lazy_attribute
    def role(self):
        assert_type(self, Any)
        return "admin" if self.is_admin else "user"

    @factory.lazy_attribute_sequence
    def email(self, n):
        assert_type(self, Any)
        assert_type(n, int)
        return f"{self.name}{n}@example.com"

    @factory.container_attribute
    def path(self, containers):
        assert_type(self, Any)
        assert_type(containers, tuple[Any, ...])
        return "path"

    @factory.sequence
    def code(n):
        assert_type(n, int)
        return str(n)

    @factory.iterator
    def color():
        yield "red"

    @factory.lazy_attribute
    def annotated(obj: User) -> str:
        return obj.name
"#,
);

factory_boy_testcase!(
    test_declaration_decorators_outside_factory,
    r#"
from typing import Self, assert_type

import factory

class NotAFactory:
    @factory.post_generation
    def hook(self, create, extracted, **kwargs):
        assert_type(self, Self)
"#,
);

// At runtime the hook receives a `Special`, because `SpecialFactory` overrides the model.
// The hook is checked once, against the model of the factory that defines it.
factory_boy_testcase!(
    test_post_generation_uses_defining_factory_model,
    r#"
from typing import assert_type

import factory

class Item:
    name: str

class Special:
    title: str

class ItemFactory(factory.Factory):
    class Meta:
        model = Item

    @factory.post_generation
    def hook(self, create, extracted, **kwargs):
        assert_type(self, Item)

class SpecialFactory(ItemFactory):
    class Meta:
        model = Special

assert_type(SpecialFactory(), Special)
"#,
);

// Binding decides which `self.<attr>` assignments define instance attributes before it knows
// the decorator, so it still treats the first parameter of the hook as the receiver.
factory_boy_testcase!(
    bug = "The hook's `self.<attr>` assignment defines an attribute on the factory",
    test_post_generation_self_assignment,
    r#"
import factory

class Item:
    name: str

class ItemFactory(factory.Factory):
    class Meta:
        model = Item

    @factory.post_generation
    def hook(self, create, extracted, **kwargs):
        self.extra = 1  # E: Object of class `Item` has no attribute `extra`

ItemFactory.extra  # E: Instance-only attribute `extra` of class `ItemFactory` is not visible on the class
"#,
);
