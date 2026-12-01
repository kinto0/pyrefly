/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as fs from 'fs';
import * as path from 'path';
import {
    loadPageSinceVersions,
    loadVersionPolicy,
} from '../docsVersion/loadVersionPolicy';
import { checkSinceVersion } from '../docsVersion/versions';

/**
 * Checks the docs' real version tags against the real release state, so that
 * a release cut (which changes `version.bzl` and `release_notes/`) fails CI
 * when it invalidates a tag. The docs build enforces the same rules.
 */
const websiteDir = path.resolve(__dirname, '../..');
const docsDir = path.join(websiteDir, 'docs');
const policy = loadVersionPolicy(path.dirname(websiteDir));

test('page since versions are valid', async () => {
    const pageSince = await loadPageSinceVersions(docsDir, policy);
    expect(Object.keys(pageSince).length).toBeGreaterThan(0);
});

test('<Since> versions are valid', () => {
    const errors: string[] = [];
    let count = 0;
    for (const file of fs.readdirSync(docsDir, { recursive: true, encoding: 'utf8' })) {
        if (!/\.mdx?$/.test(file)) {
            continue;
        }
        const content = fs.readFileSync(path.join(docsDir, file), 'utf8');
        for (const [tag] of content.matchAll(/<Since\b[^>]*>/g)) {
            count++;
            const version = /\bversion="([^"]*)"/.exec(tag)?.[1];
            const error =
                version == null
                    ? 'needs a literal version="X.Y.Z" attribute'
                    : checkSinceVersion(version, policy);
            if (error != null) {
                errors.push(`${file}: ${tag}: ${error}`);
            }
        }
    }
    expect(count).toBeGreaterThan(0);
    expect(errors).toEqual([]);
});
