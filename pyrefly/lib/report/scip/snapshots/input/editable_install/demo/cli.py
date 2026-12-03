# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# The project is installed in editable mode, from an older version whose stale metadata
# also lists `demo`. Its symbols should still belong to demo-pkg 0.2.0.
from demo.core import greet

print(greet("cli"))
