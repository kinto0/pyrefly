/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { checkSinceVersion, type VersionPolicy } from './versions';

/**
 * Remark plugin that fails the build on invalid `<Since version="...">` tags,
 * and marks tags used inside a paragraph as `inline` so that `Since` renders
 * them as a `<span>`.
 */
export default function remarkSincePlugin(policy: VersionPolicy) {
    return (tree: any, file: { path?: string }) => {
        const walk = (node: any): void => {
            const isFlow = node.type === 'mdxJsxFlowElement';
            if ((isFlow || node.type === 'mdxJsxTextElement') && node.name === 'Since') {
                const version = node.attributes.find(
                    (attr: any) => attr.name === 'version'
                )?.value;
                const where = `${file.path ?? 'unknown file'}:${node.position?.start.line}`;
                if (typeof version !== 'string') {
                    throw new Error(`${where}: <Since> needs a literal version="X.Y.Z" attribute`);
                }
                const error = checkSinceVersion(version, policy);
                if (error != null) {
                    throw new Error(`${where}: invalid <Since> version: ${error}`);
                }
                if (!isFlow) {
                    node.attributes.push({ type: 'mdxJsxAttribute', name: 'inline', value: null });
                }
            }
            node.children?.forEach(walk);
        };
        walk(tree);
    };
}
