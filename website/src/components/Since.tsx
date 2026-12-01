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
    version: string;
    /** Set by `remarkSincePlugin` for tags inside a paragraph. */
    inline?: boolean;
    children?: React.ReactNode;
}

/**
 * Marks docs content as introduced in `version`, and grays it out when the
 * docs version selector is set to an older release.
 */
export default function Since({
    version,
    inline,
    children,
}: Props): React.ReactElement {
    const { available, badge, selected } = useSinceStatus(version);
    const Tag = inline ? 'span' : 'div';
    return (
        <Tag
            className={clsx(
                inline ? styles.inline : styles.block,
                !available && styles.unavailable
            )}
            title={available ? undefined : `Not available in ${selected}`}>
            {badge != null && <span className={styles.badge}>{badge}</span>}
            {children}
        </Tag>
    );
}
