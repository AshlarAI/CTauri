// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Read and write text and RGBA images on the system clipboard.
 *
 * This package is also accessible with `window.__TAURI__.clipboard` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { invoke } from './core'
import { Image, type JsImage, transformImage } from './image'

/** Options for writing text to the clipboard. */
export interface WriteTextOptions {
  /** Optional label describing the clipboard contents. */
  label?: string
}

/**
 * Reads plain UTF-8 text from the system clipboard.
 */
export async function readText(): Promise<string> {
  return invoke<string>('plugin:clipboard-manager|read_text')
}

/**
 * Writes plain UTF-8 text to the system clipboard.
 *
 * @param text - Text content to place on the clipboard.
 * @param opts - Optional write options.
 */
export async function writeText(
  text: string,
  opts?: WriteTextOptions
): Promise<void> {
  return invoke('plugin:clipboard-manager|write_text', {
    text,
    label: opts?.label
  })
}

/**
 * Reads an RGBA image from the system clipboard as a managed {@linkcode Image} resource.
 */
export async function readImage(): Promise<Image> {
  return invoke<number>('plugin:clipboard-manager|read_image').then(
    (rid) => new Image(rid)
  )
}

/**
 * Writes an image to the system clipboard.
 *
 * @param image - Image resource, path, or raw bytes convertible via {@linkcode transformImage}.
 */
export async function writeImage(image: JsImage): Promise<void> {
  return invoke('plugin:clipboard-manager|write_image', {
    image: transformImage(image)
  })
}

/**
 * Clears the system clipboard contents.
 */
export async function clear(): Promise<void> {
  return invoke('plugin:clipboard-manager|clear')
}
