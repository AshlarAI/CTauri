// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Native system dialogs for opening and saving files, alerts, and prompts.
 *
 * This package is also accessible with `window.__TAURI__.dialog` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'

/** Extension filter for the file dialog. */
export interface DialogFilter {
  /** Filter name displayed in the dialog. */
  name: string
  /** Extensions to filter, without a leading `.` (for example `['png', 'jpg']`). */
  extensions: string[]
}

/** Options for the {@linkcode open} file/folder dialog. */
export interface OpenDialogOptions {
  /** The title of the dialog window. */
  title?: string
  /** The filters of the dialog. */
  filters?: DialogFilter[]
  /** Initial directory or file path. */
  defaultPath?: string
  /** Whether the dialog allows selecting multiple items. */
  multiple?: boolean
  /** Whether the dialog is a directory selection or not. */
  directory?: boolean
  /** Whether the dialog allows creating directories on macOS. */
  canCreateDirectories?: boolean
  /** Whether to recursively access directories (accepted for API compatibility). */
  recursive?: boolean
}

/** Options for the {@linkcode save} file dialog. */
export interface SaveDialogOptions {
  /** The title of the dialog window. */
  title?: string
  /** The filters of the dialog. */
  filters?: DialogFilter[]
  /** Initial directory or file path. */
  defaultPath?: string
  /** Whether the dialog allows creating directories on macOS. */
  canCreateDirectories?: boolean
}

/** Result returned by {@linkcode message}. */
export type MessageDialogResult = 'Yes' | 'No' | 'Ok' | 'Cancel' | string

/** Options for the {@linkcode message} dialog. */
export interface MessageDialogOptions {
  /** The title of the dialog. Defaults to the app name. */
  title?: string
  /** The kind of the dialog. Defaults to `'info'`. */
  kind?: 'info' | 'warning' | 'error'
  /** Text of the OK button. */
  okLabel?: string
  /** Text of the Cancel button. */
  cancelLabel?: string
  /** Custom or preset buttons to display in the dialog. */
  buttons?:
    | 'Ok'
    | 'OkCancel'
    | 'YesNo'
    | 'YesNoCancel'
    | { ok: string }
    | { ok: string; cancel: string }
    | { yes: string; no: string; cancel: string }
}

/** Options for the {@linkcode ask} and {@linkcode confirm} dialogs. */
export interface ConfirmDialogOptions {
  /** The title of the dialog. Defaults to the app name. */
  title?: string
  /** The kind of the dialog. Defaults to `'info'`. */
  kind?: 'info' | 'warning' | 'error'
  /** Text of the affirmative button. */
  okLabel?: string
  /** Text of the negative/cancel button. */
  cancelLabel?: string
}

/** Return type of {@linkcode open} based on the `multiple` option. */
export type OpenDialogReturn<T extends OpenDialogOptions> =
  T['multiple'] extends true ? string[] | null : string | null

/**
 * Open a file or directory selection dialog.
 *
 * The selected paths are returned as a string (single selection), an array of strings
 * (`multiple: true`), or `null` if cancelled.
 */
export async function open<T extends OpenDialogOptions>(
  options?: T
): Promise<OpenDialogReturn<T>> {
  return invoke<OpenDialogReturn<T>>('plugin:dialog|open', {
    options: options ?? {}
  })
}

/**
 * Open a file save dialog.
 *
 * Returns the chosen path, or `null` if the dialog was cancelled.
 */
export async function save(options?: SaveDialogOptions): Promise<string | null> {
  return invoke<string | null>('plugin:dialog|save', {
    options: options ?? {}
  })
}

function normalizeMessageOptions(
  options?: string | MessageDialogOptions
): MessageDialogOptions {
  if (typeof options === 'string') {
    return { title: options }
  }
  return options ?? {}
}

/**
 * Shows a message dialog with an `Ok` button (or custom buttons).
 *
 * Resolves to the clicked button identifier (`'Ok'`, `'Cancel'`, `'Yes'`, `'No'`, or custom label).
 */
export async function message(
  message: string,
  options?: string | MessageDialogOptions
): Promise<MessageDialogResult> {
  const opts = normalizeMessageOptions(options)
  return invoke<MessageDialogResult>('plugin:dialog|message', {
    message,
    title: opts.title,
    kind: opts.kind,
    okButtonLabel: opts.okLabel,
    cancelButtonLabel: opts.cancelLabel,
    buttons: opts.buttons
  })
}

/**
 * Shows a question dialog with `Yes` and `No` buttons.
 *
 * Resolves to `true` if the user clicked the affirmative button.
 */
export async function ask(
  message: string,
  options?: string | ConfirmDialogOptions
): Promise<boolean> {
  const opts = normalizeMessageOptions(options)
  return invoke<boolean>('plugin:dialog|ask', {
    message,
    title: opts.title,
    kind: opts.kind,
    okButtonLabel: opts.okLabel,
    cancelButtonLabel: opts.cancelLabel
  })
}

/**
 * Shows a confirmation dialog with `Ok` and `Cancel` buttons.
 *
 * Resolves to `true` if the user clicked the affirmative button.
 */
export async function confirm(
  message: string,
  options?: string | ConfirmDialogOptions
): Promise<boolean> {
  const opts = normalizeMessageOptions(options)
  return invoke<boolean>('plugin:dialog|confirm', {
    message,
    title: opts.title,
    kind: opts.kind,
    okButtonLabel: opts.okLabel,
    cancelButtonLabel: opts.cancelLabel
  })
}
