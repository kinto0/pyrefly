# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from typing import assert_type

import torch
from shape_extensions import assert_shape, IntTuple
from torch.ao.quantization.observer import PerChannelMinMaxObserver


# TODO: BUG: The overlay declares `per_tensor_symmetric` but not the other schemes
# that Torch defines.
def test_quantization_schemes() -> None:
    schemes = (
        torch.per_tensor_affine,  # E: No attribute `per_tensor_affine`
        torch.per_channel_affine,  # E: No attribute `per_channel_affine`
        torch.per_channel_symmetric,  # E: No attribute `per_channel_symmetric`
        # E: No attribute `per_channel_affine_float_qparams`
        torch.per_channel_affine_float_qparams,
    )
    assert all(isinstance(scheme, torch.qscheme) for scheme in schemes)
    assert len(set(schemes)) == len(schemes)
    assert_type(torch.per_tensor_symmetric, torch.qscheme)

    # https://docs.pytorch.org/docs/stable/generated/torch.ao.quantization.observer.PerChannelMinMaxObserver.html
    observer = PerChannelMinMaxObserver(
        ch_axis=0,
        qscheme=torch.per_channel_symmetric,  # E: No attribute `per_channel_symmetric`
    )
    observer(torch.tensor(((-1.0, 1.0), (-2.0, 2.0))))
    scale, zero_point = observer.calculate_qparams()
    assert_shape(scale.shape, IntTuple, runtime=(2,))
    assert zero_point.tolist() == [128, 128]
