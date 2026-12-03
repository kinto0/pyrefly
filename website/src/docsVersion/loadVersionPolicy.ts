/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as fs from 'fs';
import * as path from 'path';
import { DEFAULT_PARSE_FRONT_MATTER } from '@docusaurus/utils';
import {
    BASELINE_VERSION,
    checkSinceVersion,
    compareVersions,
    nextMinorVersion,
    parseRelease,
    sortNewestFirst,
    type VersionPolicy,
} from './versions';

const RELEASE_NOTES_RE = /^release-notes-v(.+)\.md$/;
const VERSION_BZL_RE = /^VERSION = "([^"]+)"\s*$/m;

/** Reads the Pyrefly version that `version.bzl` declares for the checkout. */
export function loadPyreflyVersion(repoRoot: string): string {
    const versionBzl = fs.readFileSync(
        path.join(repoRoot, 'version.bzl'),
        'utf8'
    );
    const version = VERSION_BZL_RE.exec(versionBzl)?.[1];
    if (version == null) {
        throw new Error('Could not find VERSION in version.bzl');
    }
    return version;
}

/**
 * Reads the released versions from the release notes and `version.bzl`, and
 * the next version from `version.bzl`. A release cut can land its release
 * notes after the `version.bzl` bump, so a release version in `version.bzl`
 * counts as released on its own.
 */
export function loadVersionPolicy(repoRoot: string): VersionPolicy {
    const currentVersion = loadPyreflyVersion(repoRoot);
    const released = new Set(
        fs
            .readdirSync(path.join(repoRoot, 'release_notes'))
            .map((file) => RELEASE_NOTES_RE.exec(file)?.[1])
            .concat(currentVersion)
            .filter(
                (version): version is string =>
                    version != null &&
                    parseRelease(version) != null &&
                    compareVersions(version, BASELINE_VERSION) >= 0
            )
    );
    return {
        released: sortNewestFirst(released),
        nextMinor: nextMinorVersion(currentVersion),
    };
}

/**
 * Collects the `since:` front matter of every doc, keyed by doc id (the path
 * relative to `docsDir` without its extension). Front matter is parsed the way
 * Docusaurus parses it, as YAML. Throws on invalid versions.
 */
export async function loadPageSinceVersions(
    docsDir: string,
    policy: VersionPolicy
): Promise<Record<string, string>> {
    const result: Record<string, string> = {};
    const files = fs.readdirSync(docsDir, { recursive: true, encoding: 'utf8' });
    for (const file of files) {
        if (!/\.mdx?$/.test(file)) {
            continue;
        }
        const filePath = path.join(docsDir, file);
        const { frontMatter } = await DEFAULT_PARSE_FRONT_MATTER({
            filePath,
            fileContent: fs.readFileSync(filePath, 'utf8'),
        });
        const since = frontMatter.since;
        if (since === undefined) {
            continue;
        }
        const where = `Invalid \`since\` front matter in ${file}`;
        // YAML reads an unquoted `1.6` as a number, so only strings can be versions.
        if (typeof since !== 'string') {
            throw new Error(
                `${where}: ${JSON.stringify(since)} is not a string; write the full X.Y.Z version`
            );
        }
        const error = checkSinceVersion(since, policy);
        if (error != null) {
            throw new Error(`${where}: ${error}`);
        }
        const docId = file.replace(/\.mdx?$/, '').split(path.sep).join('/');
        result[docId] = since;
    }
    return result;
}
