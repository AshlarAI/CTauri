// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * The Tauri API allows you to interface with the backend layer.
 *
 * This module exposes all other modules as an object where the key is the module name, and the value is the module exports.
 * @example
 * ```typescript
 * import { event, window, path } from '@tauri-apps/api'
 * ```
 *
 * ### Vanilla JS API
 *
 * The above import syntax is for JavaScript/TypeScript with a bundler. If you're using vanilla JavaScript, you can use the global `window.__TAURI__` object instead. It requires `app.withGlobalTauri` configuration option enabled.
 *
 * @example
 * ```js
 * const { event, window: tauriWindow, path } = window.__TAURI__;
 * ```
 *
 * @module
 */

import * as app from './app'
import * as autostart from './autostart'
import * as clipboard from './clipboard'
import * as core from './core'
import * as deepLink from './deepLink'
import * as dialog from './dialog'
import * as dpi from './dpi'
import * as event from './event'
import * as globalShortcut from './globalShortcut'
import * as image from './image'
import * as keepAwake from './keepAwake'
import * as menu from './menu'
import * as mocks from './mocks'
import * as notification from './notification'
import * as opener from './opener'
import * as path from './path'
import * as tray from './tray'
import * as updater from './updater'
import * as webview from './webview'
import * as webviewWindow from './webviewWindow'
import * as window from './window'
import * as windowState from './windowState'

export {
  app,
  autostart,
  clipboard,
  core,
  deepLink,
  dialog,
  dpi,
  event,
  globalShortcut,
  image,
  keepAwake,
  menu,
  mocks,
  notification,
  opener,
  path,
  tray,
  updater,
  webview,
  webviewWindow,
  window,
  windowState
}
