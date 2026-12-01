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

/**
 * Catches docs for a new feature that are missing a version tag, which would
 * otherwise show the feature as available since 1.0.0. The lists below are
 * frozen: a new error kind, config option, or IDE setting needs a `<Since>`
 * tag, and a new page needs `since:` front matter or an entry in
 * `PAGES_WITHOUT_SINCE`.
 */

const websiteDir = path.resolve(__dirname, '../..');
const docsDir = path.join(websiteDir, 'docs');

/** The error kinds in Pyrefly 1.0.0. */
const ERROR_KINDS_IN_1_0_0 = new Set([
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

/** The config options in Pyrefly 1.0.0, under their current names. */
const CONFIG_OPTIONS_IN_1_0_0 = new Set([
    'Sub-Configs', 'baseline', 'build-system', 'check-unannotated-defs',
    'conda-environment', 'disable-project-excludes-heuristics',
    'disable-search-path-heuristics', 'disable-type-errors-in-ide', 'enabled-ignores',
    'errors', 'extra-file-extensions', 'fallback-python-interpreter-name',
    'ignore-errors-in-generated-code', 'ignore-missing-imports', 'infer-return-types',
    'infer-with-first-use', 'min-severity', 'output-format', 'permissive-ignores',
    'preset', 'project-excludes', 'project-includes', 'python-interpreter-path',
    'python-platform', 'python-version', 'recursion-depth-limit',
    'recursion-overflow-handler', 'replace-imports-with-any', 'search-path',
    'site-packages-path', 'skip-interpreter-query', 'skip-lsp-config-indexing',
    'spec-compliant-overloads', 'strict-callable-subtyping', 'sub-config',
    'typeshed-path', 'untyped-def-behavior', 'use-ignore-files',
]);

/** The IDE settings in Pyrefly 1.0.0. */
const IDE_SETTINGS_IN_1_0_0 = new Set([
    'analysis.diagnosticMode', 'analysis.importFormat', 'analysis.inlayHints',
    'pyrefly.commentFoldingRanges', 'pyrefly.extraPaths', 'pyrefly.lspArguments',
    'pyrefly.lspPath', 'pyrefly.trace.server', 'pyrefly.typeErrorDisplayStatusVersion',
    'python.analysis.completeFunctionParens', 'python.analysis.showHoverGoToLinks',
    'python.defaultInterpreterPath', 'python.pyrefly.configPath',
    'python.pyrefly.disableLanguageServices', 'python.pyrefly.disableTypeErrors',
    'python.pyrefly.disabledLanguageServices', 'python.pyrefly.displayTypeErrors',
    'python.pyrefly.runnableCodeLens', 'python.pyrefly.streamDiagnostics',
    'python.pyrefly.syncNotebooks', 'python.pyrefly.typeCheckingMode', 'pythonPath',
]);

/**
 * Pages without `since:` front matter: pages from 1.0.0, and pages that don't
 * document a single Pyrefly feature, such as guides and tutorials. Internal
 * pages under `fb/` are not checked, since they are not published.
 */
const PAGES_WITHOUT_SINCE = new Set([
    'IDE', 'IDE-features', 'autotype', 'compare', 'configuration', 'django',
    'error-kinds', 'error-suppressions', 'import-resolution', 'index', 'installation',
    'migrate/index', 'migrate/mypy/config-reference', 'migrate/mypy/error-codes',
    'migrate/mypy/ignore-missing-imports', 'migrate/mypy/index', 'migrate/mypy/plugins',
    'migrate/mypy/strict-mode', 'migrate/pylint', 'migrate/pyright/config-reference',
    'migrate/pyright/diagnostics-reference', 'migrate/pyright/index',
    'migrate/pyright/missing-imports', 'migrate/pyright/strict-mode', 'pants',
    'pydantic', 'pydantic-lax-conversions', 'pyrefly-faq', 'pytest',
    'python-features-and-peps', 'python-typing-for-beginners', 'report', 'stubgen',
    'tensor-shapes', 'tensor-shapes-ai-porting', 'tensor-shapes-contributing',
    'tensor-shapes-jaxtyping', 'tensor-shapes-reference', 'tensor-shapes-related-work',
    'tensor-shapes-setup', 'tensor-shapes-tutorial-advanced',
    'tensor-shapes-tutorial-architectures', 'tensor-shapes-tutorial-basics',
    'tensor-shapes-tutorial-loops', 'typing-for-python-developers', 'wasm',
]);

/**
 * Maps each heading that `headingRe` matches to whether a `<Since>` block with
 * a `version` encloses it.
 */
function headingsInSince(content: string, headingRe: RegExp): Map<string, boolean> {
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
        const heading = headingRe.exec(line);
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

const NAME_HEADING = /^#{2,6} `([^`]+)`/;

test.each([
    ['error-kinds.mdx', /^## (\S+)\s*$/, ERROR_KINDS_IN_1_0_0],
    ['configuration.mdx', NAME_HEADING, CONFIG_OPTIONS_IN_1_0_0],
    ['IDE.mdx', NAME_HEADING, IDE_SETTINGS_IN_1_0_0],
])('%s tags everything added after 1.0.0', (file, headingRe, known) => {
    const content = fs.readFileSync(path.join(docsDir, file), 'utf8');
    const headings = headingsInSince(content, headingRe);
    expect(headings.size).toBeGreaterThan(0);
    const untagged = [...headings]
        .filter(([name, tagged]) => !tagged && !known.has(name))
        .map(([name]) => name);
    const wronglyTagged = [...headings]
        .filter(([name, tagged]) => tagged && known.has(name))
        .map(([name]) => name);
    expect({ untagged, wronglyTagged }).toEqual({ untagged: [], wronglyTagged: [] });
});

test('pages have since: front matter or are listed in PAGES_WITHOUT_SINCE', async () => {
    const pageSince = await loadPageSinceVersions(
        docsDir,
        loadVersionPolicy(path.dirname(websiteDir))
    );
    const pages = fs
        .readdirSync(docsDir, { recursive: true, encoding: 'utf8' })
        .filter((file) => /\.mdx?$/.test(file))
        .map((file) => file.replace(/\.mdx?$/, '').split(path.sep).join('/'))
        .filter((page) => !page.startsWith('fb/'));
    const unlisted = pages.filter(
        (page) => !(page in pageSince) && !PAGES_WITHOUT_SINCE.has(page)
    );
    const stale = [...PAGES_WITHOUT_SINCE].filter(
        (page) => !pages.includes(page) || page in pageSince
    );
    expect({ unlisted, stale }).toEqual({ unlisted: [], stale: [] });
});
