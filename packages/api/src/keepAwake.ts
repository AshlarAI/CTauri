// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Prevent the system from entering idle sleep while an operation is active.
 *
 * This package is also accessible with `window.__TAURI__.keepAwake` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'

/**
 * Enables or disables the system keep-awake assertion.
 *
 * @param active - Whether to keep the system awake (`true`) or release the assertion (`false`).
 */
export async function setKeepAwake(active: boolean): Promise<void> {
  return invoke<void>('plugin:keep-awake|set', { active })
}

/**
 * Returns whether the system keep-awake assertion is currently active.
 */
export async function isKeepAwakeActive(): Promise<boolean> {
  return invoke<boolean>('plugin:keep-awake|active')
}
