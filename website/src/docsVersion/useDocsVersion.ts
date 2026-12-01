/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { useEffect, useSyncExternalStore } from 'react';
import { useHistory, useLocation } from '@docusaurus/router';
import useDocusaurusContext from '@docusaurus/useDocusaurusContext';
import { BASELINE_VERSION, DEV, compareMinors, isAvailableIn } from './versions';

/** Build-time data exposed through `customFields.docsVersions`. */
export interface DocsVersionData {
    /** Released versions, newest first. */
    released: string[];
    /** The release that `dev` will become. */
    nextMinor: string;
    /** `since:` front matter keyed by doc id. */
    pageSince: Record<string, string>;
}

/** The localStorage and sessionStorage key. */
const KEY = 'pyrefly-docs-version';
/** The URL query parameter. */
const PARAM = 'version';
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

type StorageName = 'localStorage' | 'sessionStorage';
/** Versions that could not be saved, such as when site data is blocked. */
const unsaved = new Map<StorageName, string>();

function read(name: StorageName): string | null {
    const version = unsaved.get(name);
    if (version != null) {
        return version;
    }
    try {
        return window[name].getItem(KEY);
    } catch {
        return null;
    }
}

function write(name: StorageName, version: string): void {
    try {
        window[name].setItem(KEY, version);
        unsaved.delete(name);
    } catch {
        unsaved.set(name, version);
    }
}

/**
 * The places a selected version can come from, in priority order: the URL,
 * this tab's session, and the reader's saved choice. JSON keeps the snapshot
 * comparable by value.
 *
 * The URL only counts for an entry opened by a full page load, whose history
 * state is null. The router sets state on every entry it creates or replaces,
 * so going back to a page whose URL holds an older version keeps the tab's
 * current version.
 */
function readCandidates(): string {
    return JSON.stringify([
        window.history.state == null
            ? new URLSearchParams(window.location.search).get(PARAM)
            : null,
        read('sessionStorage'),
        read('localStorage'),
    ]);
}

export function withVersion(
    location: { pathname: string; search: string; hash: string },
    version: string
) {
    const params = new URLSearchParams(location.search);
    params.set(PARAM, version);
    return { ...location, search: `?${params}` };
}

/** The first known version among the candidates, or the latest release. */
function resolve(candidates: string, released: string[]): string {
    return (
        (JSON.parse(candidates) as (string | null)[]).find(
            (version) =>
                version != null && (version === DEV || released.includes(version))
        ) ?? released[0]
    );
}

export function useDocsVersionData(): DocsVersionData {
    return useDocusaurusContext().siteConfig.customFields
        ?.docsVersions as DocsVersionData;
}

/**
 * The version selected in the docs version selector: `dev` or a released
 * version. Defaults to the latest release, which is also what the server
 * renders. Selecting a version saves it as the reader's choice.
 */
export function useDocsVersion(): [string, (version: string) => void] {
    const { released } = useDocsVersionData();
    const history = useHistory();
    const selected = resolve(
        useSyncExternalStore(subscribe, readCandidates, () => '[]'),
        released
    );
    const setSelected = (version: string) => {
        write('localStorage', version);
        write('sessionStorage', version);
        history.replace(withVersion(history.location, version));
        listeners.forEach((listener) => listener());
    };
    return [selected, setSelected];
}

/**
 * Keeps `?version=` in a docs page's URL equal to the selected version, so a
 * shared link opens the same version. A version from a link also applies to
 * the rest of the tab's session, because Docusaurus drops query parameters
 * when navigating, but it does not change the reader's saved choice.
 */
export function useDocsVersionUrl(selected: string, enabled: boolean): void {
    const { released } = useDocsVersionData();
    const history = useHistory();
    const location = useLocation();
    useEffect(() => {
        if (!enabled) {
            return;
        }
        // Read the version again instead of using `selected`: the first render
        // after hydration uses the server's version, not the URL's.
        const candidates = readCandidates();
        const current = resolve(candidates, released);
        // Only a version from a link is kept for the session, so a tab
        // otherwise follows the reader's saved choice.
        if (JSON.parse(candidates)[0] === current) {
            write('sessionStorage', current);
        }
        // `location` is the rendered location, which lags behind the URL
        // while Docusaurus loads a route. Replacing the URL again with the
        // same value would count as a navigation and scroll to the top.
        const { location: url } = history;
        // Replacing also sets the entry's history state, so its URL stops
        // counting as a link (see `readCandidates`).
        if (
            window.history.state == null ||
            new URLSearchParams(url.search).get(PARAM) !== current
        ) {
            history.replace(withVersion(url, current));
        }
    }, [enabled, history, location, released, selected]);
}

/**
 * The badges to show for content tagged with `version` and `deprecated`, and
 * why it is grayed out for the selected version, if it is. Content is grayed
 * out before it is added and after it is deprecated.
 */
export function useSinceStatus(
    version: string | undefined,
    deprecated: string | undefined
): { badges: string[]; grayedOut: string | null } {
    const { released, nextMinor } = useDocsVersionData();
    const [selected] = useDocsVersion();
    const badges: string[] = [];
    if (version != null && !released.includes(version)) {
        badges.push(`Coming in ${version}`);
    } else if (version != null && version !== BASELINE_VERSION) {
        badges.push(`Added in ${version}`);
    }
    const deprecatedBadge =
        deprecated === BASELINE_VERSION
            ? 'Deprecated'
            : deprecated != null && released.includes(deprecated)
              ? `Deprecated in ${deprecated}`
              : `Will be deprecated in ${deprecated}`;
    if (deprecated != null) {
        badges.push(deprecatedBadge);
    }
    // `dev` is the upcoming release, so a deprecation scheduled for a later
    // release doesn't apply to it yet.
    const deprecatedIn = selected === DEV ? nextMinor : selected;
    // Deprecated content still works in the minor release that deprecates it,
    // including its patches. The baseline marks content that was deprecated
    // before it.
    const isDeprecated =
        deprecated != null &&
        (deprecated === BASELINE_VERSION || compareMinors(deprecated, deprecatedIn) < 0);
    const grayedOut =
        version != null && !isAvailableIn(version, selected)
            ? `Not available in ${selected}`
            : isDeprecated
              ? deprecatedBadge
              : null;
    return { badges, grayedOut };
}
