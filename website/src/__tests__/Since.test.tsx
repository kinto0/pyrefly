/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as React from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { hydrateRoot, type Root } from 'react-dom/client';
import { TextEncoder } from 'util';
import Since from '../components/Since';
import DocsVersionSelector from '../components/DocsVersionSelector';

jest.mock('@docusaurus/useDocusaurusContext', () => () => ({
    siteConfig: {
        customFields: {
            docsVersions: {
                released: ['1.5.0', '1.4.0', '1.0.0'],
                nextMinor: '1.6.0',
                pageSince: {},
            },
        },
    },
}));
jest.mock('@docusaurus/plugin-content-docs/client', () => ({
    useActivePlugin: () => ({ pluginId: 'default' }),
}));
jest.mock('@docusaurus/router', () => {
    const location = () => ({
        pathname: window.location.pathname,
        search: window.location.search,
        hash: window.location.hash,
    });
    const history = {
        get location() {
            return location();
        },
        // Like the real router, this sets history state on the entry.
        replace: (to: { pathname: string; search: string; hash: string }) =>
            window.history.replaceState({}, '', to.pathname + to.search + to.hash),
    };
    // While Docusaurus loads a route, the rendered location lags behind the URL.
    let rendered: ReturnType<typeof location> | null = null;
    return {
        useHistory: () => history,
        useLocation: () => rendered ?? location(),
        freezeRenderedLocation: (frozen: boolean) => {
            rendered = frozen ? location() : null;
        },
    };
}, { virtual: true });
const { freezeRenderedLocation } = jest.requireMock('@docusaurus/router') as {
    freezeRenderedLocation: (frozen: boolean) => void;
};

describe('Since', () => {
    beforeEach(() => {
        window.localStorage.clear();
        window.sessionStorage.clear();
        window.history.replaceState(null, '', '/docs/page');
    });

    const renderTagged = () =>
        render(
            <>
                <DocsVersionSelector />
                <Since version="1.4.0">old feature</Since>
                <Since version="1.5.0">latest feature</Since>
                <Since version="1.6.0">dev feature</Since>
            </>
        );
    const isGray = (text: string) =>
        screen.getByText(text).getAttribute('title') != null;
    const select = (version: string) =>
        fireEvent.change(screen.getByLabelText('Pyrefly version'), {
            target: { value: version },
        });

    test('defaults to the latest release', () => {
        renderTagged();
        expect(window.location.search).toBe('?version=1.5.0');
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

    test('grays out content newer than the selected version', () => {
        renderTagged();
        select('1.4.0');
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, true, true]);
        select('dev');
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, false, false]);
        expect(window.localStorage.getItem('pyrefly-docs-version')).toBe('dev');
        expect(window.location.search).toBe('?version=dev');
    });

    test('grays out deprecated content from its deprecation on', () => {
        render(
            <>
                <DocsVersionSelector />
                <Since deprecated="1.4.0">old setting</Since>
                <Since version="1.4.0" deprecated="1.5.0">short-lived setting</Since>
                <Since deprecated="1.0.0">always deprecated</Since>
                <Since version="1.4.0" deprecated="1.4.0">deprecated on arrival</Since>
            </>
        );
        const gray = () =>
            ['old setting', 'short-lived setting', 'always deprecated', 'deprecated on arrival'].map(
                isGray
            );
        expect(screen.queryAllByText('Deprecated in 1.4.0')).toHaveLength(2);
        expect(screen.queryByText('Deprecated')).not.toBeNull();
        expect(gray()).toEqual([true, true, true, true]);
        select('1.4.0');
        expect(gray()).toEqual([true, false, true, true]);
        expect(screen.getByText('deprecated on arrival').getAttribute('title')).toBe(
            'Deprecated in 1.4.0'
        );
        select('1.0.0');
        expect(gray()).toEqual([false, true, true, true]);
        // The deprecation badge is a heads-up even before the deprecation.
        expect(screen.queryByText('Deprecated in 1.5.0')).not.toBeNull();
    });

    test('grays out a scheduled deprecation only once it is due', () => {
        render(
            <>
                <DocsVersionSelector />
                <Since deprecated="1.6.0">next release</Since>
                <Since deprecated="1.9.0">later release</Since>
            </>
        );
        expect(screen.queryByText('Will be deprecated in 1.9.0')).not.toBeNull();
        expect([isGray('next release'), isGray('later release')]).toEqual([false, false]);
        select('dev');
        expect([isGray('next release'), isGray('later release')]).toEqual([true, false]);
    });

    test('uses the URL version without saving it', () => {
        window.localStorage.setItem('pyrefly-docs-version', 'dev');
        window.history.replaceState(null, '', '/docs/page?version=1.4.0#section');
        renderTagged();
        expect([isGray('old feature'), isGray('latest feature'), isGray('dev feature')])
            .toEqual([false, true, true]);
        expect(window.location.hash).toBe('#section');
        expect(window.localStorage.getItem('pyrefly-docs-version')).toBe('dev');
    });

    test('keeps a shared link version when hydrating server-rendered HTML', () => {
        // The server renders the latest release; the page then hydrates.
        const page = (
            <>
                <DocsVersionSelector />
                <Since version="1.5.0">latest feature</Since>
            </>
        );
        // jsdom lacks TextEncoder, which the server renderer needs at load time.
        Object.assign(globalThis, { TextEncoder });
        const { renderToString } = require('react-dom/server') as typeof import('react-dom/server');
        const container = document.createElement('div');
        container.innerHTML = renderToString(page);
        document.body.appendChild(container);
        window.history.replaceState(null, '', '/docs/page?version=1.4.0');
        let root!: Root;
        act(() => {
            root = hydrateRoot(container, page);
        });
        expect(window.location.search).toBe('?version=1.4.0');
        expect(isGray('latest feature')).toBe(true);
        act(() => root.unmount());
        container.remove();
    });

    test('keeps the URL version across navigation in the same tab', () => {
        window.history.replaceState(null, '', '/docs/page?version=1.4.0');
        renderTagged().unmount();
        // Docusaurus links drop the query parameter.
        window.history.replaceState(null, '', '/docs/other');
        renderTagged();
        expect(isGray('latest feature')).toBe(true);
        expect(window.location.search).toBe('?version=1.4.0');
    });

    test('keeps the URL version across navigation when site data is blocked', () => {
        const blocked = () => {
            throw new DOMException('Blocked', 'SecurityError');
        };
        jest.spyOn(Storage.prototype, 'getItem').mockImplementation(blocked);
        jest.spyOn(Storage.prototype, 'setItem').mockImplementation(blocked);
        window.history.replaceState(null, '', '/docs/page?version=1.4.0');
        renderTagged().unmount();
        window.history.replaceState(null, '', '/docs/other');
        renderTagged();
        expect(isGray('latest feature')).toBe(true);
        expect(window.location.search).toBe('?version=1.4.0');
        // A successful save clears the in-memory versions for later tests.
        jest.restoreAllMocks();
        select('1.5.0');
    });

    test('follows a choice saved in another tab', () => {
        window.localStorage.setItem('pyrefly-docs-version', '1.5.0');
        renderTagged().unmount();
        window.localStorage.setItem('pyrefly-docs-version', '1.4.0');
        renderTagged();
        expect(isGray('latest feature')).toBe(true);
    });

    test('keeps the selected version when going back to an older URL', () => {
        window.history.replaceState(null, '', '/docs/page?version=1.4.0');
        const { unmount } = renderTagged();
        const linkEntry = window.history.state;
        select('1.5.0');
        unmount();
        // Back restores the entry the link opened, with its URL and state.
        window.history.replaceState(linkEntry, '', '/docs/page?version=1.4.0');
        renderTagged();
        expect(isGray('latest feature')).toBe(false);
        expect(window.location.search).toBe('?version=1.5.0');
        expect(window.sessionStorage.getItem('pyrefly-docs-version')).toBe('1.5.0');
    });

    test('replaces the URL once when the rendered location lags behind', () => {
        window.history.replaceState(null, '', '/docs/page?version=1.5.0');
        renderTagged();
        const replaceState = jest.spyOn(window.history, 'replaceState');
        freezeRenderedLocation(true);
        // Replacing the URL again with the same value scrolls to the top.
        select('1.4.0');
        freezeRenderedLocation(false);
        expect(replaceState).toHaveBeenCalledTimes(1);
        expect(window.location.search).toBe('?version=1.4.0');
        jest.restoreAllMocks();
    });

    test('replaces an unknown URL version with the selected version', () => {
        window.history.replaceState(null, '', '/docs/page?version=9.9.9');
        renderTagged();
        expect(isGray('dev feature')).toBe(true);
        expect(window.location.search).toBe('?version=1.5.0');
    });
});
