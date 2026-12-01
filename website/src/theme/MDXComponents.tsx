/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import MDXComponents from '@theme-original/MDXComponents';
import Since from '../components/Since';

/** Makes `<Since>` available in every doc without an import. */
export default {
    ...MDXComponents,
    Since,
};
