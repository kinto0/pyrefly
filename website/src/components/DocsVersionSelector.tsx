/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import React from 'react';
import { useActivePlugin } from '@docusaurus/plugin-content-docs/client';
import { useLocation } from '@docusaurus/router';
import DropdownNavbarItem from '@theme/NavbarItem/DropdownNavbarItem';
import {
    useDocsVersion,
    useDocsVersionData,
    useDocsVersionUrl,
    withVersion,
} from '../docsVersion/useDocsVersion';
import { DEV } from '../docsVersion/versions';
import styles from './DocsVersionSelector.module.css';

type Props = {
    mobile?: boolean;
    position?: 'left' | 'right';
    /** Closes the mobile navbar menu. */
    onClick?: () => void;
};

/**
 * Navbar dropdown that selects which Pyrefly version the docs describe. It is
 * only shown on docs pages, whose URLs it keeps in sync with the selection.
 */
export default function DocsVersionSelector({
    mobile,
    position,
    onClick,
}: Props): React.ReactElement | null {
    const activePlugin = useActivePlugin({ failfast: false });
    const { released } = useDocsVersionData();
    const [selected, setSelected] = useDocsVersion();
    const location = useLocation();
    useDocsVersionUrl(selected, activePlugin != null);
    if (activePlugin == null) {
        return null;
    }
    const items = [DEV, ...released].map((version) => {
        const { pathname, search, hash } = withVersion(location, version);
        return {
            label: version,
            // A real link, so that the version can be opened in a new tab.
            to: pathname + search + hash,
            isActive: () => version === selected,
            onClick: (e: React.MouseEvent) => {
                // A plain click switches in place, without adding a history
                // entry; modified clicks keep the browser's behavior.
                if (e.button === 0 && !(e.metaKey || e.ctrlKey || e.shiftKey || e.altKey)) {
                    e.preventDefault();
                    setSelected(version);
                    onClick?.();
                }
            },
        };
    });
    return (
        <DropdownNavbarItem
            mobile={mobile}
            position={position}
            className={mobile ? undefined : styles.desktop}
            label={mobile ? 'Pyrefly version' : selected}
            aria-label={`Pyrefly version ${selected}`}
            items={items}
        />
    );
}
