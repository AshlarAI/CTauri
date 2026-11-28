// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Handle deep link URLs and custom URL scheme registrations.
 *
 * @module
 */

import { invoke } from './core'
import { listen, type UnlistenFn } from './event'

/**
 * Returns the latest deep link URLs received by the application, or `null` if none were recorded.
 */
export async function getCurrent(): Promise<string[] | null> {
  return invoke<string[] | null>('plugin:deep-link|get_current')
}

/**
 * Registers a custom URL scheme for the current executable in the Windows registry.
 *
 * On macOS, schemes must be configured in `Info.plist` at bundle time and calling this function rejects.
 *
 * @param scheme URL scheme without `://` (for example `'myapp'`).
 */
export async function register(scheme: string): Promise<void> {
  return invoke<void>('plugin:deep-link|register', { scheme })
}

/**
 * Checks whether the given custom URL scheme is registered for this application.
 *
 * @param scheme URL scheme without `://` (for example `'myapp'`).
 */
export async function isRegistered(scheme: string): Promise<boolean> {
  return invoke<boolean>('plugin:deep-link|is_registered', { scheme })
}

/**
 * Listens for deep link URLs received while the application is running.
 *
 * @param handler Callback invoked with the received URL list.
 * @returns A function that unregisters the listener.
 */
export async function onOpenUrl(
  handler: (urls: string[]) => void
): Promise<UnlistenFn> {
  return listen<string[]>('deep-link://new-url', (event) => {
    handler(event.payload)
  })
}
