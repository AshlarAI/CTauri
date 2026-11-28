// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Built-in IPC plugin for opening URLs, paths, and revealing items in the system file manager.

use crate::{
  Runtime, Webview, command,
  plugin::{Builder, TauriPlugin},
};

use super::OpenerExt;

/// Normalizes an optional application name from IPC arguments, treating blank strings as `None`.
pub(crate) fn normalize_with_arg(with: Option<String>) -> Option<String> {
  with.and_then(|app| {
    let trimmed = app.trim();
    if trimmed.is_empty() {
      None
    } else {
      Some(trimmed.to_string())
    }
  })
}

#[command(root = "crate")]
async fn open_url<R: Runtime>(
  webview: Webview<R>,
  url: String,
  with: Option<String>,
) -> crate::Result<()> {
  let with = normalize_with_arg(with);
  crate::async_runtime::spawn_blocking(move || webview.opener().open_url(url, with)).await?
}

#[command(root = "crate")]
async fn open_path<R: Runtime>(
  webview: Webview<R>,
  path: String,
  with: Option<String>,
) -> crate::Result<()> {
  let with = normalize_with_arg(with);
  crate::async_runtime::spawn_blocking(move || webview.opener().open_path(path, with)).await?
}

#[command(root = "crate")]
async fn reveal_item_in_dir<R: Runtime>(webview: Webview<R>, path: String) -> crate::Result<()> {
  crate::async_runtime::spawn_blocking(move || webview.opener().reveal_item_in_dir(path)).await?
}

/// Initializes the built-in `opener` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("opener")
    .invoke_handler(crate::generate_handler![
      #![plugin(opener)]
      open_url,
      open_path,
      reveal_item_in_dir,
    ])
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn normalize_with_arg_handles_empty_and_whitespace() {
    assert_eq!(normalize_with_arg(None), None);
    assert_eq!(normalize_with_arg(Some("".into())), None);
    assert_eq!(normalize_with_arg(Some("   ".into())), None);
    assert_eq!(
      normalize_with_arg(Some("  Firefox  ".into())),
      Some("Firefox".into())
    );
  }
}
