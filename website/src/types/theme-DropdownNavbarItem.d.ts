/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 */

declare module '@theme/NavbarItem/DropdownNavbarItem' {
    import type { MouseEvent, ReactNode } from 'react';

    export interface Props {
        readonly label: ReactNode;
        readonly items: readonly {
            readonly label: string;
            readonly to: string;
            readonly isActive?: () => boolean;
            readonly onClick?: (e: MouseEvent) => void;
        }[];
        readonly className?: string;
        readonly 'aria-label'?: string;
        readonly mobile?: boolean;
        readonly position?: 'left' | 'right';
    }

    export default function DropdownNavbarItem(props: Props): ReactNode;
}
