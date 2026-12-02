/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use crate::django_testcase;
use crate::test::django::util::django_env;
use crate::testcase;

django_testcase!(
    test_annotate_adds_keyword_attributes_to_rows,
    r#"
from typing import assert_type

from django.db import models
from django.db.models.query import QuerySet

class Article(models.Model):
    title = models.CharField(max_length=100)

annotated = Article.objects.annotate(extra_title=models.F("title"))
plain_queryset: QuerySet[Article, Article] = annotated
assert_type(annotated.create(title="plain"), Article)

article = annotated[0]
plain_article: Article = article
assert_type(article.title, str)
assert_type(article.extra_title, str)
Article().extra_title  # E: Object of class `Article` has no attribute `extra_title`

filtered = annotated.filter(title="kept")[0]
assert_type(filtered.extra_title, str)

for chained in annotated.annotate(second_title=models.F("title")):
    assert_type(chained.extra_title, str)
    assert_type(chained.second_title, str)

for values_row in Article.objects.values("title").annotate(extra_title=models.F("title")):
    values_row.extra_title  # E: Object of class `dict` has no attribute `extra_title`
"#,
);

// https://github.com/pyrefly-org/pyrefly/issues/5677
django_testcase!(
    test_annotate_attributes_survive_generic_calls,
    r#"
from typing import assert_type

from django.db import models

class Article(models.Model):
    title = models.CharField(max_length=100)

annotated = Article.objects.annotate(extra=models.F("title"))

for a in annotated:
    assert_type(a.extra, str)
for b in annotated.only("title"):
    assert_type(b.extra, str)
for c in annotated.iterator():
    assert_type(c.extra, str)
assert_type(next(annotated.iterator()).extra, str)
for d in [annotated.get()]:
    assert_type(d.extra, str)
first = annotated.first()
if first is not None:
    assert_type(first.extra, str)

def returned():
    return Article.objects.annotate(extra=models.F("title"))

for e in returned():
    assert_type(e.extra, str)
"#,
);

django_testcase!(
    test_many_chained_annotate_calls,
    r#"
from typing import assert_type

from django.db import models

class Article(models.Model):
    title = models.CharField(max_length=100)

qs = Article.objects.annotate(a0=models.F("title"))
qs = qs.annotate(a1=models.F("title")).filter(title="x")
qs = qs.annotate(a2=models.F("title")).only("title")
qs = qs.annotate(a3=models.F("title")).exclude(title="y")
qs = qs.annotate(a4=models.F("title")).order_by("title")
qs = qs.annotate(a5=models.F("title")).distinct()
qs = qs.annotate(a6=models.F("title")).all()
qs = qs.annotate(a7=models.F("title"))

row = qs.get()
plain_row: Article = row
assert_type(row.title, str)
assert_type(row.a0, str)
assert_type(row.a7, str)
row.missing  # E: Object of class `Article` has no attribute `missing`
"#,
);

django_testcase!(
    test_annotate_preserves_member_types,
    r#"
from typing import assert_type

from django.db import models

class Article(models.Model):
    title = models.CharField(max_length=100)

    def total(self) -> int:
        return 0

    @property
    def headline(self) -> str:
        return self.title

row = Article.objects.annotate(total=models.Count("id"), headline=models.F("title")).get()
assert_type(row.total(), int)
assert_type(row.headline, str)
"#,
);

django_testcase!(
    test_annotate_mixed_generic_inputs,
    r#"
from typing import assert_type

from django.db import models

class Article(models.Model):
    title = models.CharField(max_length=100)

def pick_right[T](left: T, right: T) -> T:
    return right

def identity[T](value: T) -> T:
    return value

annotated = Article.objects.annotate(extra=models.Value(1)).get()
plain = Article.objects.get()
assert_type(identity(annotated).extra, int)
pick_right(annotated, plain).extra  # E: Object of class `Article` has no attribute `extra`
pick_right(plain, annotated).extra  # E: Object of class `Article` has no attribute `extra`
"#,
);

django_testcase!(
    test_annotate_does_not_make_row_callable,
    r#"
from typing import assert_type

from django.db import models

class Article(models.Model):
    title = models.CharField(max_length=100)

row = Article.objects.annotate(__call__=models.Value(1)).get()
assert_type(row.__call__, int)
row()  # E: Expected a callable, got `Article`
"#,
);

django_testcase!(
    test_annotate_mixed_custom_queryset_inputs,
    r#"
from typing import assert_type

from django.db import models

class ArticleQuerySet(models.QuerySet["Article"]): ...

class Article(models.Model):
    title = models.CharField(max_length=100)

def pick_right[T](left: T, right: T) -> T:
    return right

def check(qs: ArticleQuerySet) -> None:
    annotated = qs.annotate(extra=models.Value(1))
    assert_type(annotated.get().extra, int)
    pick_right(annotated, qs).get().extra  # E: Object of class `Article` has no attribute `extra`
    pick_right(qs, annotated).get().extra  # E: Object of class `Article` has no attribute `extra`
"#,
);

django_testcase!(
    test_annotate_expression_types,
    r#"
from decimal import Decimal
from typing import Any, assert_type

from django.db import models

class Author(models.Model):
    name = models.CharField(max_length=100)

class Book(models.Model):
    author = models.ForeignKey(Author, on_delete=models.CASCADE, related_name="books")
    price = models.DecimalField(max_digits=8, decimal_places=2)

has_books = models.Exists(Book.objects.filter(author=models.OuterRef("pk")))
total = models.Sum("books__price")
total_int = models.Sum("books__price", output_field=models.IntegerField())

for author in Author.objects.annotate(
    n_books=models.Count("books"),
    has_books=has_books,
    total=total,
    total_int=total_int,
    name_copy=models.F("name"),
    constant=models.Value(1),
    unknown=models.Func("name"),
):
    assert_type(author.n_books, int)
    assert_type(author.has_books, bool)
    assert_type(author.total, Decimal | None)
    assert_type(author.total_int, int | None)
    assert_type(author.name_copy, str)
    assert_type(author.constant, int)
    assert_type(author.unknown, Any)
    author.n_books + "x"  # E: `+` is not supported between `int` and `Literal['x']`

for book in Book.objects.annotate(
    author_key=models.F("author"),
    price_copy=models.F("price"),
    total=models.Sum(models.F("price")),
    total_default=models.Sum("price", default=Decimal(0)),
    total_output=models.Sum("price", output_field=models.IntegerField(), default=0),
    text=models.Value(1, output_field=models.CharField()),
):
    assert_type(book.author_key, int)
    assert_type(book.price_copy, Decimal)
    assert_type(book.total, Decimal | None)
    assert_type(book.total_default, Decimal)
    assert_type(book.total_output, int)
    assert_type(book.text, str)
"#,
);

django_testcase!(
    test_annotate_output_fields_and_unknown_expressions,
    r#"
from typing import Any, assert_type

from django.db import models
from django.db.models.functions import Cast, Coalesce, Concat, Length

class Article(models.Model):
    title = models.CharField(max_length=100)
    number = models.IntegerField(null=True)

def count() -> models.Count:
    return models.Count("pk")

for article in Article.objects.annotate(
    length=Length("title"),
    text=Cast("pk", models.CharField()),
    wrapped=models.ExpressionWrapper(models.F("pk"), models.IntegerField()),
    n=count(),
    smallest=models.Min("number"),
    largest=models.Max("number", default=0),
    nullable=models.F(name="number"),
    literal=models.Value(value="hello"),
    unsupported=models.Value(object()),
    unsupported_expression=models.Value(models.F("title")),
    unresolved=models.F("missing"),
    nullable_default=models.Sum("number", default=models.Value(None)),
    coalesced=Coalesce("number", models.Value(0)),
    concatenated=Concat("number", models.Value(""), output_field=models.CharField()),
):
    assert_type(article.length, int)
    assert_type(article.text, str)
    assert_type(article.wrapped, int)
    assert_type(article.n, int)
    assert_type(article.smallest, int | None)
    assert_type(article.largest, int)
    assert_type(article.nullable, int | None)
    assert_type(article.literal, str)
    assert_type(article.unsupported, Any)
    assert_type(article.unsupported_expression, Any)
    assert_type(article.unresolved, Any)
    assert_type(article.nullable_default, int | None)
    assert_type(article.coalesced, int)
    assert_type(article.concatenated, str)
"#,
);

django_testcase!(
    test_annotate_sql_null_and_numeric_aggregates,
    r#"
from decimal import Decimal
from typing import assert_type
from django.db import models
from django.db.models.functions import Cast, Length

class Author(models.Model):
    name = models.CharField(max_length=100)

class Book(models.Model):
    title = models.CharField(max_length=100)
    subtitle = models.CharField(max_length=100, null=True)
    author = models.ForeignKey(Author, on_delete=models.CASCADE, null=True, related_name="books")
    pages = models.IntegerField()
    in_print = models.BooleanField()
    price = models.DecimalField(max_digits=8, decimal_places=2)

length = Length("subtitle")
for book in Book.objects.annotate(
    length=length,
    title_length=Length("title"),
    cast_subtitle=Cast("subtitle", models.IntegerField()),
    author_length=Length("author__name"),
    in_print_count=models.Sum("in_print"),
    in_print_default=models.Sum("in_print", default=0),
    mean_pages=models.Avg("pages"),
    mean_price=models.Avg("price"),
    mean_default=models.Avg("pages", default=0),
    mean_output=models.Avg("pages", output_field=models.DecimalField()),
    case=models.Case(models.When(in_print=True, then=models.Value(1))),
    case_default=models.Case(models.When(in_print=True, then=models.Value(1)), default=0),
    case_nullable=models.Case(models.When(in_print=True, then="subtitle"), default=models.Value("fallback")),
    case_output=models.Case(models.When(in_print=True, then=models.Value(1)), output_field=models.IntegerField()),
):
    assert_type(book.length, int | None)
    assert_type(book.title_length, int)
    assert_type(book.cast_subtitle, int | None)
    assert_type(book.author_length, int | None)
    assert_type(book.in_print_count, int | None)
    assert_type(book.in_print_default, int)
    assert_type(book.mean_pages, float | None)
    assert_type(book.mean_price, Decimal | None)
    assert_type(book.mean_default, float)
    assert_type(book.mean_output, Decimal | None)
    assert_type(book.case, int | None)
    assert_type(book.case_default, int)
    assert_type(book.case_nullable, str | None)
    assert_type(book.case_output, int | None)

for author in Author.objects.annotate(length=Length("books__title")):
    assert_type(author.length, int | None)
"#,
);

django_testcase!(
    test_annotate_expression_subclasses,
    r#"
from typing import assert_type
from django.db import models

class Book(models.Model):
    title = models.CharField(max_length=100)
    in_print = models.BooleanField()

class FieldReference(models.F):
    pass

class LiteralValue(models.Value):
    pass

class Total(models.Sum):
    pass

for book in Book.objects.annotate(
    title_copy=FieldReference("title"),
    literal=LiteralValue("hello"),
    total=Total("in_print"),
):
    assert_type(book.title_copy, str)
    assert_type(book.literal, str)
    assert_type(book.total, int | None)
"#,
);

django_testcase!(
    test_annotate_aliases_and_transforms,
    r#"
from typing import Any, assert_type
from django.db import models

class Book(models.Model):
    title = models.CharField(max_length=100)
    pages = models.IntegerField()

for book in Book.objects.annotate(n=models.Count("*")).annotate(copy=models.F("n")):
    assert_type(book.copy, int)
for book in Book.objects.annotate(n=models.Count("*"), copy=models.F("n")):
    assert_type(book.copy, int)
for book in Book.objects.annotate(transformed=models.F("title__custom_transform")):
    assert_type(book.transformed, Any)
"#,
);

testcase!(
    test_annotate_cross_module_reverse_lookup,
    {
        let mut env = django_env();
        env.add(
            "recipients",
            r#"
from django.db import models
class Recipient(models.Model):
    pass
"#,
        );
        env.add(
            "streams",
            r#"
from django.db import models
from recipients import Recipient
class Subscription(models.Model):
    recipient = models.ForeignKey(Recipient, on_delete=models.CASCADE)
"#,
        );
        env
    },
    r#"
from typing import assert_type
from django.db import models
from recipients import Recipient
from streams import Subscription

class Message(models.Model):
    recipient = models.ForeignKey(Recipient, on_delete=models.CASCADE)

for message in Message.objects.annotate(count=models.Count("recipient__subscription")):
    assert_type(message.count, int)
"#,
);
