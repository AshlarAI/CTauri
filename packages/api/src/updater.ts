// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

/**
 * Check for, download, and install application updates.
 *
 * This package is also accessible with `window.__TAURI__.updater` when [`app.withGlobalTauri`](https://v2.tauri.app/reference/config/#withglobaltauri) in `tauri.conf.json` is set to `true`.
 *
 * @module
 */

import { Channel, Resource, invoke } from './core'

/** Options for {@linkcode check}. */
export interface CheckOptions {
  /** Request headers to send with the update manifest check. */
  headers?: HeadersInit
  /** Request timeout in milliseconds. */
  timeout?: number
  /** Proxy URL to use when checking for and downloading updates. */
  proxy?: string
  /** Target identifier override (for example `darwin-aarch64` or `windows-x86_64`). */
  target?: string
}

/** Options for {@linkcode Update.download}. */
export interface DownloadOptions {
  /** Request headers to send when downloading the update artifact. */
  headers?: HeadersInit
  /** Request timeout in milliseconds. */
  timeout?: number
}

/** Options for {@linkcode Update.install}. */
export interface InstallOptions {
  /** Whether the Windows installer should relaunch the app after installation. */
  restartAfterInstall?: boolean
}

/** Progress event emitted while downloading an update package. */
export type DownloadEvent =
  | {
      event: 'Started'
      data: {
        contentLength?: number
      }
    }
  | {
      event: 'Progress'
      data: {
        chunkLength: number
      }
    }
  | {
      event: 'Finished'
    }

interface UpdateMetadata {
  rid: number
  currentVersion: string
  version: string
  date?: string
  body?: string
  rawJson: Record<string, unknown>
}

function normalizeHeaders(
  headers?: HeadersInit
): Array<[string, string]> | undefined {
  if (!headers) {
    return undefined
  }
  return Array.from(new Headers(headers).entries())
}

/**
 * Represents an available application update returned by {@linkcode check}.
 */
export class Update extends Resource {
  /** Whether an update is available. */
  available: boolean
  /** Currently running application version. */
  currentVersion: string
  /** Announced update version. */
  version: string
  /** Optional release publication date in RFC 3339 format. */
  date?: string
  /** Optional release notes body. */
  body?: string
  /** Raw JSON manifest returned by the update endpoint. */
  rawJson: Record<string, unknown>
  #downloadedBytesRid?: number

  constructor(metadata: UpdateMetadata) {
    super(metadata.rid)
    this.available = true
    this.currentVersion = metadata.currentVersion
    this.version = metadata.version
    this.date = metadata.date
    this.body = metadata.body
    this.rawJson = metadata.rawJson
  }

  /**
   * Downloads and verifies the update package without installing it yet.
   *
   * Call {@linkcode Update.install} afterwards to apply the downloaded update.
   */
  async download(
    onEvent?: (progress: DownloadEvent) => void,
    options?: DownloadOptions
  ): Promise<void> {
    const channel = new Channel<DownloadEvent>()
    if (onEvent) {
      channel.onmessage = onEvent
    }

    const bytesRid = await invoke<number>('plugin:updater|download', {
      rid: this.rid,
      onEvent: channel,
      headers: normalizeHeaders(options?.headers),
      timeout: options?.timeout
    })
    this.#downloadedBytesRid = bytesRid
  }

  /**
   * Installs the update package previously downloaded by {@linkcode Update.download}.
   */
  async install(options?: InstallOptions): Promise<void> {
    if (this.#downloadedBytesRid === undefined) {
      throw new Error(
        'Update has not been downloaded yet. Call download() before install().'
      )
    }

    const bytesRid = this.#downloadedBytesRid
    this.#downloadedBytesRid = undefined

    return invoke('plugin:updater|install', {
      updateRid: this.rid,
      bytesRid,
      restartAfterInstall: options?.restartAfterInstall
    })
  }

  /**
   * Downloads, verifies, and installs the update package in one step.
   */
  async downloadAndInstall(
    onEvent?: (progress: DownloadEvent) => void,
    options?: DownloadOptions & InstallOptions
  ): Promise<void> {
    const channel = new Channel<DownloadEvent>()
    if (onEvent) {
      channel.onmessage = onEvent
    }

    return invoke('plugin:updater|download_and_install', {
      rid: this.rid,
      onEvent: channel,
      headers: normalizeHeaders(options?.headers),
      timeout: options?.timeout,
      restartAfterInstall: options?.restartAfterInstall
    })
  }

  /**
   * Releases the underlying Rust update and downloaded-bytes resources.
   */
  override async close(): Promise<void> {
    if (this.#downloadedBytesRid !== undefined) {
      const bytesRid = this.#downloadedBytesRid
      this.#downloadedBytesRid = undefined
      await invoke('plugin:resources|close', { rid: bytesRid }).catch(() => {})
    }
    return super.close()
  }
}

/**
 * Checks configured endpoints for an application update.
 *
 * Returns an {@linkcode Update} instance when a newer release is available, or `null` otherwise.
 */
export async function check(options?: CheckOptions): Promise<Update | null> {
  const metadata = await invoke<UpdateMetadata | null>('plugin:updater|check', {
    headers: normalizeHeaders(options?.headers),
    timeout: options?.timeout,
    proxy: options?.proxy,
    target: options?.target
  })

  return metadata ? new Update(metadata) : null
}
