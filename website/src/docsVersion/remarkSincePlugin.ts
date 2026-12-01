/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { checkSinceTag, type VersionPolicy } from './versions';

/**
 * Remark plugin that fails the build on invalid `<Since>` tags,
 * and marks tags used inside a paragraph as `inline` so that `Since` renders
 * them as a `<span>`.
 */
export default function remarkSincePlugin(policy: VersionPolicy) {
    return (tree: any, file: { path?: string }) => {
        const walk = (node: any): void => {
            const isFlow = node.type === 'mdxJsxFlowElement';
            if ((isFlow || node.type === 'mdxJsxTextElement') && node.name === 'Since') {
                const where = `${file.path ?? 'unknown file'}:${node.position?.start.line}`;
                const attribute = (name: string): string | undefined => {
                    const value = node.attributes.find((attr: any) => attr.name === name)?.value;
                    if (value !== undefined && typeof value !== 'string') {
                        throw new Error(`${where}: <Since> ${name} must be a literal "X.Y.Z" string`);
                    }
                    return value;
                };
                const error = checkSinceTag(attribute('version'), attribute('deprecated'), policy);
                if (error != null) {
                    throw new Error(`${where}: invalid <Since> tag: ${error}`);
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
