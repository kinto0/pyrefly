/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { useSyncExternalStore } from 'react';
import useDocusaurusContext from '@docusaurus/useDocusaurusContext';
import { BASELINE_VERSION, DEV, isAvailableIn } from './versions';

/** Build-time data exposed through `customFields.docsVersions`. */
export interface DocsVersionData {
    /** Released versions, newest first. */
    released: string[];
    /** `since:` front matter keyed by doc id. */
    pageSince: Record<string, string>;
}

const STORAGE_KEY = 'pyrefly-docs-version';
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

function readStored(): string | null {
    try {
        return window.localStorage.getItem(STORAGE_KEY);
    } catch {
        return null;
    }
}

export function useDocsVersionData(): DocsVersionData {
    return useDocusaurusContext().siteConfig.customFields
        ?.docsVersions as DocsVersionData;
}

/**
 * The version selected in the docs version selector: `dev` or a released
 * version. Defaults to the latest release, which is also what the server
 * renders.
 */
export function useDocsVersion(): [string, (version: string) => void] {
    const { released } = useDocsVersionData();
    const stored = useSyncExternalStore(subscribe, readStored, () => null);
    const selected =
        stored != null && (stored === DEV || released.includes(stored))
            ? stored
            : released[0];
    const setSelected = (version: string) => {
        try {
            window.localStorage.setItem(STORAGE_KEY, version);
        } catch {}
        listeners.forEach((listener) => listener());
    };
    return [selected, setSelected];
}

/**
 * The selected version, whether content tagged `since` is part of it, and the
 * badge to show for the content, if any.
 */
export function useSinceStatus(since: string): {
    available: boolean;
    badge: string | null;
    selected: string;
} {
    const { released } = useDocsVersionData();
    const [selected] = useDocsVersion();
    const badge = !released.includes(since)
        ? `Coming in ${since}`
        : since !== BASELINE_VERSION
          ? `Added in ${since}`
          : null;
    return { available: isAvailableIn(since, selected), badge, selected };
}
