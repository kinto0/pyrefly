/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as fs from 'fs';
import * as path from 'path';

/**
 * The error kinds in Pyrefly 1.0.0. Every other kind was added later, so its
 * section in `error-kinds.mdx` must be wrapped in `<Since>`. This list is
 * frozen: don't add new kinds to it.
 */
const KINDS_IN_1_0_0 = new Set([
    'abstract-method-call', 'annotation-mismatch', 'assert-type', 'bad-argument-count',
    'bad-argument-type', 'bad-assignment', 'bad-class-definition',
    'bad-context-manager', 'bad-dunder-all', 'bad-function-definition', 'bad-index',
    'bad-instantiation', 'bad-keyword-argument', 'bad-match', 'bad-override',
    'bad-override-mutable-attribute', 'bad-override-param-name',
    'bad-param-name-override', 'bad-raise', 'bad-return', 'bad-specialization',
    'bad-typed-dict', 'bad-typed-dict-key', 'bad-unpacking', 'deprecated',
    'division-by-zero', 'implicit-abstract-class', 'implicit-any',
    'implicit-any-attribute', 'implicit-any-empty-container', 'implicit-any-parameter',
    'implicit-any-type-argument', 'implicit-import', 'implicitly-defined-attribute',
    'incompatible-overload-residual', 'inconsistent-inheritance',
    'inconsistent-overload', 'inconsistent-overload-default', 'internal-error',
    'invalid-annotation', 'invalid-argument', 'invalid-decorator',
    'invalid-inheritance', 'invalid-literal', 'invalid-overload', 'invalid-param-spec',
    'invalid-pattern', 'invalid-self-type', 'invalid-super-call', 'invalid-syntax',
    'invalid-type-alias', 'invalid-type-var', 'invalid-type-var-tuple',
    'invalid-variance', 'invalid-yield', 'missing-argument', 'missing-attribute',
    'missing-import', 'missing-module-attribute', 'missing-override-decorator',
    'missing-source', 'missing-source-for-stubs', 'name-mismatch', 'no-access',
    'no-matching-overload', 'non-convergent-recursion', 'non-exhaustive-match',
    'not-async', 'not-a-type', 'not-callable', 'not-iterable',
    'not-required-key-access', 'open-unpacking', 'parse-error',
    'protocol-implicitly-defined-attribute', 'read-only', 'redefinition',
    'redundant-cast', 'redundant-condition', 'reveal-type', 'unannotated-attribute',
    'unannotated-parameter', 'unannotated-protocol-member', 'unannotated-return',
    'unbound-name', 'unexpected-keyword', 'unexpected-positional-argument',
    'unimported-directive', 'unknown-name', 'unnecessary-comparison',
    'unnecessary-type-conversion', 'unreachable', 'unresolvable-dunder-all',
    'unsafe-overlap', 'unsupported', 'unsupported-delete', 'unsupported-operation',
    'untyped-import', 'unused-coroutine', 'unused-ignore', 'variance-mismatch',
]);

/**
 * Maps each `## kind` heading in `error-kinds.mdx` to whether a `<Since>`
 * block with a `version` encloses it.
 */
function headingsInSince(content: string): Map<string, boolean> {
    const result = new Map<string, boolean>();
    const hasVersion: boolean[] = [];
    let inFence = false;
    for (const line of content.split(/\r?\n/)) {
        if (/^\s*```/.test(line)) {
            inFence = !inFence;
        }
        if (inFence) {
            continue;
        }
        const heading = /^## (\S+)\s*$/.exec(line);
        if (heading != null) {
            result.set(heading[1], hasVersion.includes(true));
        }
        for (const [tag] of line.matchAll(/<Since\b[^>]*>|<\/Since>/g)) {
            if (tag === '</Since>') {
                hasVersion.pop();
            } else {
                hasVersion.push(/\bversion="/.test(tag));
            }
        }
    }
    return result;
}

test('error kinds added after 1.0.0 have a <Since> tag', () => {
    const content = fs.readFileSync(
        path.resolve(__dirname, '../../docs/error-kinds.mdx'),
        'utf8'
    );
    const headings = headingsInSince(content);
    expect(headings.size).toBeGreaterThan(KINDS_IN_1_0_0.size);
    const untagged = [...headings]
        .filter(([kind, tagged]) => !tagged && !KINDS_IN_1_0_0.has(kind))
        .map(([kind]) => kind);
    const wronglyTagged = [...headings]
        .filter(([kind, tagged]) => tagged && KINDS_IN_1_0_0.has(kind))
        .map(([kind]) => kind);
    expect({ untagged, wronglyTagged }).toEqual({ untagged: [], wronglyTagged: [] });
});
