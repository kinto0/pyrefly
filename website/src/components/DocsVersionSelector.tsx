/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React from 'react';
import { useActivePlugin } from '@docusaurus/plugin-content-docs/client';
import {
    useDocsVersion,
    useDocsVersionData,
    useDocsVersionUrl,
} from '../docsVersion/useDocsVersion';
import { DEV } from '../docsVersion/versions';

/**
 * Navbar dropdown that selects which Pyrefly version the docs describe. It is
 * only shown on docs pages, whose URLs it keeps in sync with the selection.
 */
export default function DocsVersionSelector(): React.ReactElement | null {
    const activePlugin = useActivePlugin({ failfast: false });
    const { released } = useDocsVersionData();
    const [selected, setSelected] = useDocsVersion();
    useDocsVersionUrl(selected, activePlugin != null);
    if (activePlugin == null) {
        return null;
    }
    return (
        <select
            className="navbar__item"
            aria-label="Pyrefly version"
            value={selected}
            onChange={(e) => setSelected(e.target.value)}>
            {[DEV, ...released].map((version) => (
                <option key={version} value={version}>
                    {version}
                </option>
            ))}
        </select>
    );
}
