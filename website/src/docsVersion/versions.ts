/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

/**
 * Version logic for the docs version selector. Docs mark content with the
 * Pyrefly release that introduced it (`<Since version="1.3.0">` or a `since:`
 * front matter field). Untagged content is treated as present in 1.0.0.
 */

/** Selector entry that shows unreleased content. */
export const DEV = 'dev';

export const BASELINE_VERSION = '1.0.0';

type Triple = [number, number, number];

const RELEASE_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const CARGO_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-dev\.\d+)?$/;

export function parseRelease(version: string): Triple | null {
    const match = RELEASE_RE.exec(version);
    return match == null
        ? null
        : [Number(match[1]), Number(match[2]), Number(match[3])];
}

function parseOrThrow(version: string): Triple {
    const parsed = parseRelease(version);
    if (parsed == null) {
        throw new Error(`Not a release version: ${version}`);
    }
    return parsed;
}

export function compareVersions(a: string, b: string): number {
    const [x, y] = [parseOrThrow(a), parseOrThrow(b)];
    return x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
}

/** Compares only the major and minor versions, so patch releases tie. */
export function compareMinors(a: string, b: string): number {
    const [x, y] = [parseOrThrow(a), parseOrThrow(b)];
    return x[0] - y[0] || x[1] - y[1];
}

/** Sorts release versions from newest to oldest. */
export function sortNewestFirst(versions: Iterable<string>): string[] {
    return [...versions].sort((a, b) => compareVersions(b, a));
}

/**
 * The release that new features go into by default: the crate version
 * without its `-dev.N` suffix, or the following minor if the crate version is
 * itself a release.
 */
export function nextMinorVersion(cargoVersion: string): string {
    const match = CARGO_RE.exec(cargoVersion);
    if (match == null) {
        throw new Error(`Unexpected Pyrefly crate version: ${cargoVersion}`);
    }
    const [major, minor, patch] = [1, 2, 3].map((i) => Number(match[i]));
    return match[4] != null
        ? `${major}.${minor}.${patch}`
        : `${major}.${minor + 1}.0`;
}

export interface VersionPolicy {
    /** Released versions, newest first. */
    released: string[];
    /** See `nextMinorVersion`. */
    nextMinor: string;
}

/**
 * Returns an error message if `version` is not a valid `since` tag, or null if
 * it is. A valid tag is a released version, the next minor version, or an
 * unreleased patch on the latest released minor.
 */
export function checkSinceVersion(
    version: string,
    { released, nextMinor }: VersionPolicy
): string | null {
    const parsed = parseRelease(version);
    if (parsed == null) {
        return `"${version}" must be a release version like 1.2.3, not a dev version`;
    }
    if (compareVersions(version, BASELINE_VERSION) < 0) {
        return `"${version}" is older than ${BASELINE_VERSION}, the first versioned release`;
    }
    if (released.includes(version) || version === nextMinor) {
        return null;
    }
    const latest = parseOrThrow(released[0]);
    const isLatestMinor = parsed[0] === latest[0] && parsed[1] === latest[1];
    if (isLatestMinor && parsed[2] > latest[2]) {
        return null;
    }
    if (parsed[2] > 0 && compareVersions(version, released[0]) < 0) {
        return `"${version}" is an unreleased patch on an old minor version; tag it with the release it shipped in`;
    }
    return `"${version}" is not released and is not the next release (${nextMinor}) or a patch on ${latest[0]}.${latest[1]}`;
}

/**
 * Returns an error message if a `<Since>` tag's `version` and `deprecated`
 * attributes are invalid, or null if they are valid. A tag needs at least one
 * of them, and content can't be deprecated before it is added. Unlike
 * `version`, `deprecated` may name any future release, so that a deprecation
 * can be announced ahead of time.
 */
export function checkSinceTag(
    version: string | undefined,
    deprecated: string | undefined,
    policy: VersionPolicy
): string | null {
    if (version == null && deprecated == null) {
        return 'needs a version or deprecated attribute';
    }
    const scheduled =
        deprecated != null &&
        parseRelease(deprecated) != null &&
        compareVersions(deprecated, policy.released[0]) > 0;
    for (const v of [version, scheduled ? undefined : deprecated]) {
        const error = v == null ? null : checkSinceVersion(v, policy);
        if (error != null) {
            return error;
        }
    }
    if (version != null && deprecated != null && compareVersions(deprecated, version) < 0) {
        return `deprecated version "${deprecated}" is older than "${version}"`;
    }
    return null;
}

/** Whether content tagged `since` is part of the `selected` version. */
export function isAvailableIn(since: string, selected: string): boolean {
    return selected === DEV || compareVersions(since, selected) <= 0;
}
