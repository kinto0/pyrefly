# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from typing import assert_type

import torch
from shape_extensions import assert_shape, IntTuple
from torch.ao.quantization.observer import PerChannelMinMaxObserver


def test_quantization_schemes() -> None:
    schemes = (
        torch.per_tensor_affine,
        torch.per_channel_affine,
        torch.per_channel_symmetric,
        torch.per_channel_affine_float_qparams,
    )
    assert_type(
        schemes, tuple[torch.qscheme, torch.qscheme, torch.qscheme, torch.qscheme]
    )
    assert all(isinstance(scheme, torch.qscheme) for scheme in schemes)
    assert len(set(schemes)) == len(schemes)

    # https://docs.pytorch.org/docs/stable/generated/torch.ao.quantization.observer.PerChannelMinMaxObserver.html
    observer = PerChannelMinMaxObserver(
        ch_axis=0,
        qscheme=torch.per_channel_symmetric,
    )
    observer(torch.tensor(((-1.0, 1.0), (-2.0, 2.0))))
    scale, zero_point = observer.calculate_qparams()
    assert_shape(scale.shape, IntTuple, runtime=(2,))
    assert zero_point.tolist() == [128, 128]
