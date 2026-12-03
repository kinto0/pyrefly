/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import * as assert from 'assert';
import * as vscode from 'vscode';
import {PythonEnvironments} from '@vscode/python-environments';
import {PythonExtension} from '@vscode/python-extension';
import {PythonEnvironment} from '../python-environment';
import {recordingChannel} from './helpers';

/**
 * esbuild bundles each test file with its own copy of these modules, so
 * replacing their `api` functions here changes what `PythonEnvironment` sees in
 * this file only.
 */
suite('PythonEnvironment', () => {
  const originalEnvsApi = PythonEnvironments.api;
  const originalPythonApi = PythonExtension.api;
  const fallback = '/fallback/bin/python';

  const context = {
    globalState: {get: () => true},
    subscriptions: [],
  } as unknown as vscode.ExtensionContext;

  setup(() => {
    PythonExtension.api = async () =>
      ({
        environments: {
          getActiveEnvironmentPath: async () => ({path: fallback}),
          onDidChangeActiveEnvironmentPath: () =>
            new vscode.Disposable(() => {}),
        },
      }) as never;
  });

  teardown(() => {
    PythonEnvironments.api = originalEnvsApi;
    PythonExtension.api = originalPythonApi;
  });

  // https://github.com/pyrefly-org/pyrefly/issues/5770
  test('Python Environments extension that exports no API', async () => {
    PythonEnvironments.api = async () => undefined as never;
    const env = new PythonEnvironment(context, recordingChannel([]));
    assert.strictEqual(await env.getInterpreterPath(), fallback);
  });

  test('Python Environments lookup that rejects', async () => {
    PythonEnvironments.api = async () =>
      ({
        getEnvironment: async () => {
          throw new Error('no environment');
        },
        onDidChangeEnvironment: () => new vscode.Disposable(() => {}),
      }) as never;
    const lines: string[] = [];
    const env = new PythonEnvironment(context, recordingChannel(lines));
    assert.strictEqual(await env.getInterpreterPath(), undefined);
    assert.deepStrictEqual(lines, [
      'Python interpreter lookup failed: Error: no environment',
    ]);
  });
});
