// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Plugin builder and IPC commands for `clipboard-manager`.

use crate::{
  AppHandle, Manager, ResourceId, Runtime, Webview, command,
  image::JsImage,
  plugin::{Builder, TauriPlugin},
};

use super::ClipboardExt;

/// Initializes the `clipboard-manager` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("clipboard-manager")
    .invoke_handler(crate::generate_handler![
      #![plugin(clipboard_manager)]
      read_text,
      write_text,
      read_image,
      write_image,
      clear,
    ])
    .build()
}

#[command(root = "crate")]
async fn read_text<R: Runtime>(app: AppHandle<R>) -> crate::Result<String> {
  app.clipboard().read_text()
}

#[command(root = "crate")]
async fn write_text<R: Runtime>(
  app: AppHandle<R>,
  text: String,
  #[allow(unused_variables)] label: Option<String>,
) -> crate::Result<()> {
  app.clipboard().write_text(text)
}

#[command(root = "crate")]
async fn read_image<R: Runtime>(
  app: AppHandle<R>,
  webview: Webview<R>,
) -> crate::Result<ResourceId> {
  let image = app.clipboard().read_image()?;
  let mut resources_table = webview.resources_table();
  Ok(resources_table.add(image))
}

#[command(root = "crate")]
async fn write_image<R: Runtime>(
  app: AppHandle<R>,
  webview: Webview<R>,
  image: JsImage,
) -> crate::Result<()> {
  let resources_table = webview.resources_table();
  let image = image.into_img(&resources_table)?;
  app.clipboard().write_image(&image)
}

#[command(root = "crate")]
async fn clear<R: Runtime>(app: AppHandle<R>) -> crate::Result<()> {
  app.clipboard().clear()
}
