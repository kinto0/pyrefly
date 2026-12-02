# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# Upstream: https://github.com/pytorch/pytorch/blob/v2.12.1/torch/nn/modules/sparse.py

from __future__ import annotations

from typing import assert_type

import torch
import torch.nn as nn
from shape_extensions import assert_shape


def test_embedding_from_pretrained() -> None:
    embedding = nn.Embedding.from_pretrained(torch.ones((10, 3)), freeze=False)
    assert_type(embedding, nn.Embedding[10, 3])
    assert embedding.weight.requires_grad
    assert not nn.Embedding.from_pretrained(torch.ones((10, 3))).weight.requires_grad
    assert_shape(embedding(torch.tensor([[1, 2]])).shape, (1, 2, 3))
