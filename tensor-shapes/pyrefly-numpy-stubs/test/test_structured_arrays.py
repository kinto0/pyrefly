# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type

import numpy as np
from shape_extensions import assert_raises, assert_shape, IntTuple


def test_structured_field_access() -> None:
    values = np.zeros(5, dtype=[("emg", "f4", (16,)), ("time", "f8")])
    # A field can carry its own subarray shape, so field access is gradual.
    assert_shape(values["emg"].shape, IntTuple, runtime=(5, 16))
    assert_shape(values["time"].shape, IntTuple, runtime=(5,))
    # A list of field names keeps the receiver's shape.
    selected = values[["time", "emg"]]
    assert_type(selected, np.ndarray[[5], np.dtype[np.void]])
    assert_shape(selected.shape, (5,))
    values[["time"]] = 2.5
    assert values["time"].tolist() == [2.5] * 5


def test_plain_arrays_reject_field_names() -> None:
    with assert_raises(IndexError):
        np.ones(5)["time"]  # E: No matching overload
