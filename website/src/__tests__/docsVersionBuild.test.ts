/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import {
    loadPageSinceVersions,
    loadVersionPolicy,
} from '../docsVersion/loadVersionPolicy';
import remarkSincePlugin from '../docsVersion/remarkSincePlugin';

const policy = { released: ['1.5.0', '1.4.1', '1.4.0', '1.0.0'], nextMinor: '1.6.0' };

describe('loadVersionPolicy', () => {
    let root: string;
    const write = (file: string, content = '') => {
        fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
        fs.writeFileSync(path.join(root, file), content);
    };

    beforeEach(() => {
        root = fs.mkdtempSync(path.join(os.tmpdir(), 'docs-version-'));
        for (const v of ['0.64.0', '1.0.0', '1.1.0-dev.1', '1.1.0', '1.10.0']) {
            write(`release_notes/release-notes-v${v}.md`);
        }
        write('release_notes/release_notes_template.md');
    });

    afterEach(() => fs.rmSync(root, { recursive: true }));

    test('reads releases since 1.0.0 from release notes', () => {
        write('version.bzl', 'VERSION = "1.11.0-dev.2"\n');
        expect(loadVersionPolicy(root)).toEqual({
            released: ['1.10.0', '1.1.0', '1.0.0'],
            nextMinor: '1.11.0',
        });
    });

    test('counts a release in version.bzl as released before its notes land', () => {
        write('version.bzl', 'VERSION = "1.11.0"\n');
        expect(loadVersionPolicy(root)).toEqual({
            released: ['1.11.0', '1.10.0', '1.1.0', '1.0.0'],
            nextMinor: '1.12.0',
        });
    });

    test('collects and validates page front matter', async () => {
        write('docs/a.mdx', '---\ntitle: A\nsince: 1.4.0  # comment\n---\n# A');
        write('docs/sub/b.md', '---\nsince: "1.6.0"\n---\n');
        write('docs/c.mdx', '---\ntitle: C\n---\nsince: 1.4.2\n');
        const docsDir = path.join(root, 'docs');
        await expect(loadPageSinceVersions(docsDir, policy)).resolves.toEqual({
            a: '1.4.0',
            'sub/b': '1.6.0',
        });
        write('docs/d.mdx', '---\nsince: 1.4.2\n---\n');
        await expect(loadPageSinceVersions(docsDir, policy)).rejects.toThrow(
            'd.mdx: "1.4.2" is an unreleased patch'
        );
        write('docs/d.mdx', '---\nsince: 1.10\n---\n');
        await expect(loadPageSinceVersions(docsDir, policy)).rejects.toThrow(
            'd.mdx: 1.1 is not a string'
        );
    });
});

describe('remarkSincePlugin', () => {
    const since = (type: string, version: unknown, deprecated?: unknown) => ({
        type,
        name: 'Since',
        attributes: [
            { type: 'mdxJsxAttribute', name: 'version', value: version },
            ...(deprecated === undefined
                ? []
                : [{ type: 'mdxJsxAttribute', name: 'deprecated', value: deprecated }]),
        ],
        position: { start: { line: 3 } },
        children: [],
    });
    const run = (node: any) =>
        remarkSincePlugin(policy)({ type: 'root', children: [node] }, { path: 'x.mdx' });

    test('marks inline tags', () => {
        const flow = since('mdxJsxFlowElement', '1.4.0');
        const text = since('mdxJsxTextElement', '1.4.0');
        run(flow);
        run({ type: 'paragraph', children: [text] });
        expect(flow.attributes.map((a) => a.name)).toEqual(['version']);
        expect(text.attributes.map((a) => a.name)).toEqual(['version', 'inline']);
    });

    test('rejects invalid versions with their location', () => {
        expect(() => run(since('mdxJsxFlowElement', '1.4.2'))).toThrow(
            'x.mdx:3: invalid <Since> tag'
        );
        expect(() =>
            run(since('mdxJsxFlowElement', { type: 'mdxJsxAttributeValueExpression' }))
        ).toThrow('version must be a literal');
    });

    test('checks deprecated versions', () => {
        expect(() => run(since('mdxJsxFlowElement', undefined, '1.5.0'))).not.toThrow();
        expect(() => run(since('mdxJsxFlowElement', '1.4.0', '1.6.0'))).not.toThrow();
        expect(() => run(since('mdxJsxFlowElement', undefined))).toThrow(
            'needs a version or deprecated attribute'
        );
        expect(() => run(since('mdxJsxFlowElement', '1.5.0', '1.4.0'))).toThrow(
            'is older than "1.5.0"'
        );
        // Content can be deprecated in the release that adds it.
        expect(() => run(since('mdxJsxFlowElement', '1.5.0', '1.5.0'))).not.toThrow();
        expect(() => run(since('mdxJsxFlowElement', undefined, '1.4.2'))).toThrow(
            'unreleased patch'
        );
        // A deprecation can be scheduled for any future release.
        expect(() => run(since('mdxJsxFlowElement', undefined, '1.9.0'))).not.toThrow();
        expect(() => run(since('mdxJsxFlowElement', '1.4.0', '2.0.0'))).not.toThrow();
        expect(() => run(since('mdxJsxFlowElement', undefined, '1.9.0-dev.1'))).toThrow(
            'not a dev version'
        );
    });
});
