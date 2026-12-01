/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React from 'react';
import clsx from 'clsx';
import { useSinceStatus } from '../docsVersion/useDocsVersion';
import styles from './Since.module.css';

interface Props {
    /** The release that added the content. Untagged content is from 1.0.0. */
    version?: string;
    /** The release that deprecated the content. */
    deprecated?: string;
    /** Set by `remarkSincePlugin` for tags inside a paragraph. */
    inline?: boolean;
    children?: React.ReactNode;
}

/**
 * Marks docs content as added in `version` and deprecated in `deprecated`,
 * and grays it out when the selected version is older than `version` or not
 * older than `deprecated`.
 */
export default function Since({
    version,
    deprecated,
    inline,
    children,
}: Props): React.ReactElement {
    const { badges, grayedOut } = useSinceStatus(version, deprecated);
    const Tag = inline ? 'span' : 'div';
    return (
        <Tag
            className={clsx(
                inline ? styles.inline : styles.block,
                grayedOut != null && styles.unavailable
            )}
            title={grayedOut ?? undefined}>
            {badges.map((badge) => (
                <span key={badge} className={styles.badge}>
                    {badge}
                </span>
            ))}
            {children}
        </Tag>
    );
}
