# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# Upstream: https://github.com/pytorch/pytorch/blob/v2.12.1/torch/nn/modules/module.py

from __future__ import annotations

from typing import assert_type

import torch.nn as nn
from shape_extensions import assert_raises


def test_module_children_and_submodules() -> None:
    inner = nn.Linear(3, 4)
    model = nn.Sequential(nn.Sequential(inner), nn.ReLU())
    assert_type(list(model.children()), list[nn.Module])
    assert_type(list(model.named_children()), list[tuple[str, nn.Module]])
    assert [name for name, _ in model.named_children()] == ["0", "1"]
    # Callable through the class too, as `nn.Module.get_submodule(model, ...)`.
    submodule = nn.Module.get_submodule(model, "0.0")
    assert_type(submodule, nn.Module)
    assert submodule is inner
    with assert_raises(AttributeError):
        model.get_submodule("missing")


def test_module_dict_children() -> None:
    # `ModuleDict.__getattr__` returns a value module, so `children` must be a
    # real member rather than a value lookup.
    modules = nn.ModuleDict({"projection": nn.Linear(3, 4)})
    assert_type(list(modules.children()), list[nn.Module])
    with assert_raises(AttributeError):
        modules.get_submodule("missing")
