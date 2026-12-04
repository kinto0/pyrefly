# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape, IntTuple
from torch import Tensor


def test_sum_axis_alias() -> None:
    values = torch.ones((2, 3))
    assert_shape(values.sum(axis=-1).shape, (2,))
    assert_shape(values.sum(axis=1, keepdim=True).shape, (2, 1))


def test_nansum() -> None:
    values = torch.ones((2, 3))
    values[0, 1] = float("nan")
    assert_shape(values.nansum().shape, ())
    assert_shape(values.nansum(dim=0).shape, (3,))
    assert_shape(values.nansum(axis=-1).shape, (2,))
    assert values.nansum(axis=-1).tolist() == [2.0, 3.0]


def test_reduction_axis_lists() -> None:
    values = torch.ones((2, 3, 4))
    values[0, 1, 0] = float("nan")
    axes = [0, -1]
    assert_shape(values.sum(axis=axes).shape, IntTuple, runtime=(3,))
    assert_shape(values.nansum(axis=axes).shape, IntTuple, runtime=(3,))
    assert_shape(values.sum(axis=axes, keepdim=True).shape, IntTuple, runtime=(1, 3, 1))
    assert_shape(
        values.nansum(axis=axes, keepdim=True).shape, IntTuple, runtime=(1, 3, 1)
    )
    assert values.nansum(axis=axes).tolist() == [8.0, 7.0, 8.0]


def test_reduction_axis_aliases_on_an_unshaped_tensor() -> None:
    # Loss-module outputs and other unshaped tensors accept the same aliases.
    unshaped: Tensor = torch.ones((2, 3))
    assert_shape(unshaped.sum(axis=-1).shape, IntTuple, runtime=(2,))
    assert_shape(unshaped.nansum(axis=-1).shape, IntTuple, runtime=(2,))
