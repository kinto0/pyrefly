/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React from 'react';
import Content from '@theme-original/DocItem/Content';
import { useDoc } from '@docusaurus/plugin-content-docs/client';
import Since from '../../../components/Since';
import { useDocsVersionData } from '../../../docsVersion/useDocsVersion';

type Props = { children: React.ReactNode };

/** Applies a page's `since:` front matter to the whole page. */
export default function ContentWrapper(props: Props): React.ReactElement {
    const since = useDocsVersionData().pageSince[useDoc().metadata.id];
    const content = <Content {...props} />;
    return since == null ? content : <Since version={since}>{content}</Since>;
}
