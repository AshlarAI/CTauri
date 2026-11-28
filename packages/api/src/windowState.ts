// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Save and restore window positions, sizes, and states across launches.
 *
 * This package is also accessible with `window.__TAURI__.windowState` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'

/**
 * Bitflags controlling which window properties are saved and restored.
 */
export enum StateFlags {
  /** Save and restore the window inner size. */
  SIZE = 1 << 0,
  /** Save and restore the window outer position. */
  POSITION = 1 << 1,
  /** Save and restore the maximized state. */
  MAXIMIZED = 1 << 2,
  /** Save and restore the visibility state. */
  VISIBLE = 1 << 3,
  /** Save and restore the window decorations state. */
  DECORATIONS = 1 << 4,
  /** Save and restore the fullscreen state. */
  FULLSCREEN = 1 << 5,
  /**
   * Default flags used during automatic boot restore.
   * Omits `VISIBLE` so windows configured with `visible: false` remain hidden until explicitly shown.
   */
  DEFAULT = SIZE | POSITION | MAXIMIZED | DECORATIONS | FULLSCREEN,
  /** Save and restore all supported window state flags. */
  ALL = SIZE | POSITION | MAXIMIZED | VISIBLE | DECORATIONS | FULLSCREEN
}

/**
 * Saves the state of all open windows to disk.
 *
 * @param flags - Flags controlling which properties to persist. Defaults to {@linkcode StateFlags.DEFAULT}.
 */
export async function saveWindowState(
  flags: StateFlags = StateFlags.DEFAULT
): Promise<void> {
  return invoke('plugin:window-state|save_window_state', { flags })
}

/**
 * Restores the saved state for the window with the given `label`.
 *
 * @param label - Target window label.
 * @param flags - Flags controlling which properties to restore. Defaults to {@linkcode StateFlags.DEFAULT}.
 */
export async function restoreState(
  label: string,
  flags: StateFlags = StateFlags.DEFAULT
): Promise<void> {
  return invoke('plugin:window-state|restore_state', { label, flags })
}

/**
 * Restores the saved state for the current window.
 *
 * @param flags - Flags controlling which properties to restore. Defaults to {@linkcode StateFlags.DEFAULT}.
 */
export async function restoreStateCurrent(
  flags: StateFlags = StateFlags.DEFAULT
): Promise<void> {
  return invoke('plugin:window-state|restore_state_current', { flags })
}
