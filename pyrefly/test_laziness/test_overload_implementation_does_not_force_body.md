# Overload implementation does not force its body

Calling `get(0)`, where `get` is overloaded and its implementation has no
return annotation. Callers only see the overload signatures, so they
should not need the implementation's inferred return type, which comes
from `Config` in module `c`.

TODO: `c` reaches `Answers` because building the overloaded type reads
the implementation's type, including its inferred return type.

## Files

`a.py`:
```python
from b import get
x = get(0)
```

`b.py`:
```python
from typing import overload
from c import Config
@overload
def get(x: int) -> int: ...
@overload
def get(x: str) -> str: ...
def get(x):
    c = Config()
    return c.debug
```

`c.py`:
```python
class Config:
    debug: bool = False
```

## Check `a.py`

```expected
a: Solutions
b: Answers
c: Answers

(110 builtin demands hidden)
a -> b::Exports(is_special_export)
a -> b::Load(module_exists)
a -> b::Exports(export_exists)
a -> b::Exports(is_implicit_reexport)
a -> b::Exports(get_deprecated)
a -> b::KeyExport(Name("get"))
  b -> c::Exports(is_special_export)
  b -> c::Exports(is_special_export)
  b -> c::Exports(export_exists)
  b -> c::Exports(is_implicit_reexport)
  b -> c::Exports(get_deprecated)
  b -> c::KeyExport(Name("Config"))
  b -> c::KeyClassMro(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyAbstractClassCheck(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassSynthesizedFields(ClassDefIndex(0))
  b -> c::KeyClassMro(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassSynthesizedFields(ClassDefIndex(0))
  b -> c::KeyClassMro(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassSynthesizedFields(ClassDefIndex(0))
  b -> c::KeyClassMro(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassSynthesizedFields(ClassDefIndex(0))
  b -> c::KeyClassMro(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassMetadata(ClassDefIndex(0))
  b -> c::KeyClassField(ClassDefIndex(0), Name("debug"))
```
