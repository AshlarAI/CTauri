// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Manage automatic application launch at user login.
 *
 * @module
 */

import { invoke } from './core'

/**
 * Enables automatic application launch at login.
 */
export async function enable(): Promise<void> {
  return invoke<void>('plugin:autostart|enable')
}

/**
 * Disables automatic application launch at login.
 */
export async function disable(): Promise<void> {
  return invoke<void>('plugin:autostart|disable')
}

/**
 * Returns whether automatic application launch at login is currently enabled.
 */
export async function isEnabled(): Promise<boolean> {
  return invoke<boolean>('plugin:autostart|is_enabled')
}
