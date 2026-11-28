// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Register and manage system-wide global keyboard shortcuts.
 *
 * @module
 */

import { invoke } from './core'
import { listen, type UnlistenFn } from './event'

/** Key transition state of a global shortcut event. */
export type ShortcutState = 'Pressed' | 'Released'

/** Event payload emitted when a registered global shortcut is triggered. */
export interface ShortcutEvent {
  /** Unique numeric identifier of the triggered shortcut. */
  id: number
  /** Whether the shortcut was pressed or released. */
  state: ShortcutState
  /** Original shortcut string associated with the registration, if available. */
  shortcut?: string
}

/** Callback invoked when a global shortcut is triggered. */
export type ShortcutHandler = (event: ShortcutEvent) => void

const handlers = new Map<number, ShortcutHandler>()
const shortcutIds = new Map<string, number>()
let unlistenEvent: UnlistenFn | null = null

async function ensureEventListener(): Promise<void> {
  if (unlistenEvent !== null) {
    return
  }

  unlistenEvent = await listen<ShortcutEvent>(
    'global-shortcut://triggered',
    (event) => {
      const handler = handlers.get(event.payload.id)
      if (handler) {
        handler(event.payload)
      }
    }
  )
}

/**
 * Registers one or more global keyboard shortcuts with the operating system.
 *
 * @param shortcuts Single shortcut string or array of shortcut strings (for example `'CmdOrCtrl+Shift+P'`).
 * @param handler Optional callback invoked when the shortcut is pressed or released.
 */
export async function register(
  shortcuts: string | string[],
  handler?: ShortcutHandler
): Promise<void> {
  const list = Array.isArray(shortcuts) ? shortcuts : [shortcuts]
  if (handler) {
    await ensureEventListener()
  }

  for (const shortcut of list) {
    const id = await invoke<number>('plugin:global-shortcut|register', {
      shortcut
    })
    const key = shortcut.trim()
    shortcutIds.set(key, id)
    if (handler) {
      handlers.set(id, handler)
    }
  }
}

/**
 * Registers multiple global keyboard shortcuts with a shared handler.
 *
 * @param shortcuts Array of shortcut strings.
 * @param handler Callback invoked when any of the shortcuts is triggered.
 */
export async function registerAll(
  shortcuts: string[],
  handler: ShortcutHandler
): Promise<void> {
  await register(shortcuts, handler)
}

/**
 * Unregisters one or more previously registered global shortcuts.
 *
 * @param shortcuts Single shortcut string or array of shortcut strings.
 */
export async function unregister(shortcuts: string | string[]): Promise<void> {
  const list = Array.isArray(shortcuts) ? shortcuts : [shortcuts]
  for (const shortcut of list) {
    await invoke<void>('plugin:global-shortcut|unregister', { shortcut })
    const key = shortcut.trim()
    const id = shortcutIds.get(key)
    if (id !== undefined) {
      handlers.delete(id)
      shortcutIds.delete(key)
    }
  }

  if (handlers.size === 0 && unlistenEvent !== null) {
    const unlisten = unlistenEvent
    unlistenEvent = null
    unlisten()
  }
}

/**
 * Unregisters all global shortcuts registered by this application.
 */
export async function unregisterAll(): Promise<void> {
  await invoke<void>('plugin:global-shortcut|unregister_all')
  handlers.clear()
  shortcutIds.clear()

  if (unlistenEvent !== null) {
    const unlisten = unlistenEvent
    unlistenEvent = null
    unlisten()
  }
}

/**
 * Checks whether the given shortcut is currently registered by this application.
 *
 * @param shortcut Shortcut string (for example `'CmdOrCtrl+Shift+P'`).
 */
export async function isRegistered(shortcut: string): Promise<boolean> {
  return invoke<boolean>('plugin:global-shortcut|is_registered', { shortcut })
}
