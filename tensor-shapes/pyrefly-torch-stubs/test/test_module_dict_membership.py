# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type

import torch
import torch.nn as nn
from shape_extensions import assert_shape


def test_module_dict_membership_and_length() -> None:
    modules = nn.ModuleDict({"projection": nn.Linear(3, 4)})
    assert_type("projection" in modules, bool)
    assert "embedding" not in modules
    assert_type(len(modules), int)
    assert len(modules) == 1
    assert_shape(modules["projection"](torch.ones((2, 3))).shape, (2, 4))
