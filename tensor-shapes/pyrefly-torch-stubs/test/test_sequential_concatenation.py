# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import TYPE_CHECKING

import torch
import torch.nn as nn
from shape_extensions import assert_shape, IntTuple


def test_sequential_concatenation() -> None:
    first = nn.Sequential(nn.Linear(3, 4))
    second = nn.Sequential(nn.ReLU(), nn.Linear(4, 5))
    # The concatenated module types are not tracked, so the result is gradual.
    combined = first + second
    assert len(combined) == 3
    assert_shape(combined(torch.ones((2, 3))).shape, IntTuple, runtime=(2, 5))
    receiver = first
    receiver += second
    assert receiver is first
    # TODO: BUG: In-place concatenation keeps the receiver's original module types.
    assert_shape(receiver(torch.ones((2, 3))).shape, (2, 4), runtime=(2, 5))


if TYPE_CHECKING:

    def check_concatenation_requires_a_sequential(model: nn.Sequential) -> None:
        model + nn.ReLU()  # E: `+` is not supported
