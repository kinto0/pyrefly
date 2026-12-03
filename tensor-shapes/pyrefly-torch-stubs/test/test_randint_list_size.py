# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type

import torch
from shape_extensions import assert_shape, IntTuple
from torch import Tensor


def test_randint_with_a_list_size() -> None:
    size = [2, 3]
    assert_type(torch.randint(0, 100, size), Tensor)
    assert_shape(torch.randint(0, 100, size).shape, IntTuple, runtime=(2, 3))
    assert_shape(torch.randint(100, size).shape, IntTuple, runtime=(2, 3))
    assert_shape(torch.randint(0, 100, (2, 3)).shape, (2, 3))
