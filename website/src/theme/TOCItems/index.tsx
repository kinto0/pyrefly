/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React, { useEffect, useState } from 'react';
import TOCItems from '@theme-original/TOCItems';
import { useDocsVersion } from '../../docsVersion/useDocsVersion';
import styles from '../../components/Since.module.css';

type Props = { toc: readonly { value: string; id: string; level: number }[] };

/**
 * Grays out table of contents entries whose heading is grayed out by `Since`.
 * The page's `Since` blocks render in the same commit as the table of contents,
 * so the effect sees their classes for the selected version.
 */
export default function TOCItemsWrapper(props: Props): React.ReactElement {
    const [selected] = useDocsVersion();
    const [unavailable, setUnavailable] = useState<ReadonlySet<string>>(new Set());
    useEffect(() => {
        setUnavailable(
            new Set(
                props.toc
                    .filter((item) =>
                        document
                            .getElementById(item.id)
                            ?.closest(`.${styles.unavailable}`)
                    )
                    .map((item) => item.id)
            )
        );
    }, [props.toc, selected]);
    return (
        <TOCItems
            {...props}
            toc={props.toc.map((item) =>
                unavailable.has(item.id)
                    ? {
                          ...item,
                          value: `<span class="${styles.unavailable}">${item.value}</span>`,
                      }
                    : item
            )}
        />
    );
}
