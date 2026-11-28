// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Send native desktop notifications on macOS and Windows.
 *
 * This package is also accessible with `window.__TAURI__.notification` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'

/** Notification permission state returned by the operating system. */
export type PermissionState = 'granted' | 'denied' | 'prompt'

/** Options for displaying a native notification. */
export interface NotificationOptions {
  /** Optional numeric identifier for the notification. */
  id?: number
  /** Notification title. */
  title: string
  /** Optional notification body text. */
  body?: string
  /** Optional icon name or path. */
  icon?: string
  /** Optional sound name to play when displaying the notification. */
  sound?: string
  /** Optional subtitle (**macOS** only). */
  subtitle?: string
}

/**
 * Checks whether the application currently has permission to send notifications.
 */
export async function isPermissionGranted(): Promise<boolean> {
  return invoke<boolean>('plugin:notification|is_permission_granted')
}

/**
 * Requests permission from the operating system to send notifications.
 */
export async function requestPermission(): Promise<PermissionState> {
  return invoke<PermissionState>('plugin:notification|request_permission')
}

/**
 * Displays a native desktop notification.
 *
 * @param options - Notification title string or full {@linkcode NotificationOptions} object.
 */
export async function sendNotification(
  options: NotificationOptions | string
): Promise<void> {
  const payload: NotificationOptions =
    typeof options === 'string' ? { title: options } : options
  return invoke('plugin:notification|notify', { options: payload })
}
