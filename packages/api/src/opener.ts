// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Open URLs and files in their default application or reveal items in the system file manager.
 *
 * This package is also accessible with `window.__TAURI__.opener` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'

/**
 * Opens a URL with the system default handler, or with the specified application.
 *
 * @param url The URL to open (for example `https://tauri.app` or `mailto:user@example.com`).
 * @param openWith Optional application name or executable to open the URL with.
 */
export async function openUrl(
  url: string | URL,
  openWith?: string
): Promise<void> {
  await invoke('plugin:opener|open_url', {
    url: url instanceof URL ? url.toString() : url,
    with: openWith
  })
}

/**
 * Opens a file or folder path with the system default handler, or with the specified application.
 *
 * @param path The path to open.
 * @param openWith Optional application name or executable to open the path with.
 */
export async function openPath(
  path: string,
  openWith?: string
): Promise<void> {
  await invoke('plugin:opener|open_path', {
    path,
    with: openWith
  })
}

/**
 * Reveals a file or directory in the system's file manager (Finder on macOS, Explorer on Windows).
 *
 * @param path The path to reveal.
 */
export async function revealItemInDir(path: string): Promise<void> {
  await invoke('plugin:opener|reveal_item_in_dir', {
    path
  })
}
