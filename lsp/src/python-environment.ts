/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 */

import * as vscode from 'vscode';
import {PythonExtension} from '@vscode/python-extension';
import {PythonEnvironments} from '@vscode/python-environments';

const DISMISSED_KEY = 'pyrefly.dismissedPythonExtensionWarning';

interface InterpreterProvider {
  getPath(uri?: vscode.Uri): Promise<string | undefined>;
  onDidChange(callback: () => void): vscode.Disposable;
}

export class PythonEnvironment {
  private provider: Promise<InterpreterProvider | undefined>;
  private listeners: (() => void)[] = [];
  private listenerDisposables: vscode.Disposable[] = [];
  private context: vscode.ExtensionContext;
  private outputChannel: vscode.OutputChannel;

  constructor(
    context: vscode.ExtensionContext,
    outputChannel: vscode.OutputChannel,
  ) {
    this.context = context;
    this.outputChannel = outputChannel;
    this.provider = this.tryResolveProvider().then(provider => {
      if (!provider) {
        this.showInstallWarning();
      }
      return provider;
    });
    this.watchExtensionChanges();
  }

  private async tryResolveProvider(): Promise<InterpreterProvider | undefined> {
    // Prefer vscode-python-environments if available. An old version can be
    // installed but export no API, and then we fall back to ms-python.python.
    try {
      const api = await PythonEnvironments.api();
      if (api === undefined) {
        throw new Error('Python Environments extension exports no API');
      }
      return {
        async getPath(uri?: vscode.Uri) {
          const env = await api.getEnvironment(uri);
          return env?.execInfo?.run?.executable;
        },
        onDidChange(callback: () => void) {
          return api.onDidChangeEnvironment(() => callback());
        },
      };
    } catch {}

    // Fall back to ms-python.python
    try {
      const ext = await PythonExtension.api();
      return {
        async getPath(uri?: vscode.Uri) {
          const envPath =
            await ext.environments.getActiveEnvironmentPath(uri);
          return envPath.path.length > 0 ? envPath.path : undefined;
        },
        onDidChange(callback: () => void) {
          return ext.environments.onDidChangeActiveEnvironmentPath(callback);
        },
      };
    } catch {
      return undefined;
    }
  }

  private showInstallWarning() {
    if (this.context.globalState.get(DISMISSED_KEY)) {
      return;
    }
    const install = 'Install';
    const dismiss = "Don't Show Again";
    vscode.window
      .showInformationMessage(
        'Install the Python extension (ms-python.python) for improved experience with Pyrefly, including automatic Python environment detection.',
        install,
        dismiss,
      )
      .then(selection => {
        if (selection === install) {
          vscode.commands.executeCommand(
            'workbench.extensions.installExtension',
            'ms-python.python',
          );
        } else if (selection === dismiss) {
          this.context.globalState.update(DISMISSED_KEY, true);
        }
      });
  }

  private watchExtensionChanges() {
    let hadPyEnvs = !!vscode.extensions.getExtension(
      'ms-python.vscode-python-envs',
    );
    let hadMsPython = !!vscode.extensions.getExtension('ms-python.python');

    this.context.subscriptions.push(
      vscode.extensions.onDidChange(() => {
        const hasPyEnvs = !!vscode.extensions.getExtension(
          'ms-python.vscode-python-envs',
        );
        const hasMsPython = !!vscode.extensions.getExtension(
          'ms-python.python',
        );

        if (hasPyEnvs === hadPyEnvs && hasMsPython === hadMsPython) {
          return;
        }
        hadPyEnvs = hasPyEnvs;
        hadMsPython = hasMsPython;

        this.tryResolveProvider()
          .then(provider => {
            for (const d of this.listenerDisposables) {
              d.dispose();
            }
            this.listenerDisposables = [];

            this.provider = Promise.resolve(provider);

            if (provider) {
              for (const listener of this.listeners) {
                listener();
                this.listenerDisposables.push(
                  provider.onDidChange(listener),
                );
              }
            }
          })
          .catch(() => {});
      }),
    );
  }

  /**
   * Logs the error and returns `undefined` when the Python extension fails to
   * give an interpreter. A rejection here would fail the whole
   * `workspace/configuration` response, and then the language server would
   * ignore every user setting.
   */
  async getInterpreterPath(uri?: vscode.Uri): Promise<string | undefined> {
    const provider = await this.provider;
    if (!provider) {
      return undefined;
    }
    return provider.getPath(uri).catch(error => {
      this.outputChannel.appendLine(
        `Python interpreter lookup failed: ${error}`,
      );
      return undefined;
    });
  }

  async onDidChangeInterpreter(
    callback: () => void,
  ): Promise<vscode.Disposable> {
    this.listeners.push(callback);
    const provider = await this.provider;
    if (provider) {
      this.listenerDisposables.push(provider.onDidChange(callback));
    }
    return new vscode.Disposable(() => {
      const idx = this.listeners.indexOf(callback);
      if (idx >= 0) {
        this.listeners.splice(idx, 1);
      }
    });
  }
}
