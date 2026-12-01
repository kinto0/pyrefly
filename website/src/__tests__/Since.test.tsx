/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as React from 'react';
import { render, screen } from '@testing-library/react';
import Since from '../components/Since';

jest.mock('@docusaurus/useDocusaurusContext', () => () => ({
    siteConfig: {
        customFields: {
            docsVersions: { released: ['1.5.0', '1.4.0', '1.0.0'], pageSince: {} },
        },
    },
}));

describe('Since', () => {
    beforeEach(() => window.localStorage.clear());

    const renderTagged = () =>
        render(
            <>
                <Since version="1.4.0">old feature</Since>
                <Since version="1.5.0">latest feature</Since>
                <Since version="1.6.0">dev feature</Since>
            </>
        );
    const isGray = (text: string) =>
        screen.getByText(text).getAttribute('title') != null;

    test('defaults to the latest release', () => {
        renderTagged();
        expect(screen.queryByText('Coming in 1.6.0')).not.toBeNull();
        expect(screen.queryByText('Added in 1.5.0')).not.toBeNull();
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, false, true]);
    });

    test('uses the stored version', () => {
        window.localStorage.setItem('pyrefly-docs-version', '1.4.0');
        renderTagged();
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, true, true]);
    });

    test('falls back to the latest release for an unknown stored version', () => {
        window.localStorage.setItem('pyrefly-docs-version', '1.2.0');
        renderTagged();
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, false, true]);
    });
});
