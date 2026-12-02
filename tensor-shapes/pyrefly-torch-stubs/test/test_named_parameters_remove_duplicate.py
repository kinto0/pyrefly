# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type

import torch
import torch.nn as nn
from shape_extensions import assert_shape


def test_named_parameters_keeps_shared_parameters() -> None:
    shared = nn.Linear(3, 3)
    model = nn.Sequential(shared, shared)
    assert_type(
        list(model.named_parameters(remove_duplicate=False)),
        list[tuple[str, nn.Parameter]],
    )
    assert len(list(model.named_parameters())) == 2
    assert len(list(model.named_parameters(remove_duplicate=False))) == 4
    assert_shape(model(torch.ones((2, 3))).shape, (2, 3))
