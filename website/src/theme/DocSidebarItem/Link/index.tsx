/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React from 'react';
import clsx from 'clsx';
import Link from '@theme-original/DocSidebarItem/Link';
import {
    useDocsVersion,
    useDocsVersionData,
} from '../../../docsVersion/useDocsVersion';
import { isAvailableIn } from '../../../docsVersion/versions';
import styles from '../../../components/Since.module.css';

type Props = { item: { docId?: string; className?: string } };

/** Grays out links to pages whose `since:` version is not selected. */
export default function LinkWrapper(props: Props): React.ReactElement {
    const since = useDocsVersionData().pageSince[props.item.docId ?? ''];
    const [selected] = useDocsVersion();
    const available = since == null || isAvailableIn(since, selected);
    return (
        <Link
            {...props}
            item={{
                ...props.item,
                className: clsx(
                    props.item.className,
                    !available && styles.unavailable
                ),
            }}
        />
    );
}
