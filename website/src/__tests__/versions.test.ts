/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
    checkSinceVersion,
    nextMinorVersion,
    sortNewestFirst,
} from '../docsVersion/versions';

const policy = { released: ['1.5.0', '1.4.1', '1.4.0', '1.0.0'], nextMinor: '1.6.0' };

describe('checkSinceVersion', () => {
    test.each(['1.0.0', '1.4.1', '1.5.0', '1.6.0', '1.5.1', '1.5.2'])(
        'accepts %s',
        (version) => {
            expect(checkSinceVersion(version, policy)).toBeNull();
        }
    );

    test.each([
        ['1.6.0-dev.1', 'not a dev version'],
        ['1.6', 'not a dev version'],
        ['01.6.0', 'not a dev version'],
        ['0.64.0', 'older than 1.0.0'],
        ['1.4.2', 'unreleased patch on an old minor'],
        ['1.6.1', 'is not released'],
        ['1.7.0', 'is not released'],
        ['2.0.0', 'is not released'],
    ])('rejects %s', (version, message) => {
        expect(checkSinceVersion(version, policy)).toContain(message);
    });
});

describe('nextMinorVersion', () => {
    test.each([
        ['1.6.0-dev.1', '1.6.0'],
        ['2.0.0-dev.3', '2.0.0'],
        ['1.5.0', '1.6.0'],
        ['1.5.1', '1.6.0'],
    ])('%s -> %s', (cargo, expected) => {
        expect(nextMinorVersion(cargo)).toBe(expected);
    });
});

test('sortNewestFirst compares numerically', () => {
    expect(sortNewestFirst(['1.9.0', '1.10.0', '1.9.1'])).toEqual([
        '1.10.0',
        '1.9.1',
        '1.9.0',
    ]);
});
