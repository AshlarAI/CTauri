// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Built-in IPC plugin for native file and message dialogs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
  Runtime, Webview, command,
  plugin::{Builder, TauriPlugin},
};

use super::{
  DialogExt, FileDialogBuilder, FilePath, MessageDialogBuilder, MessageDialogButtons,
  MessageDialogKind, MessageDialogResult,
};

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DialogFilter {
  pub(crate) name: String,
  pub(crate) extensions: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenDialogOptions {
  pub(crate) title: Option<String>,
  #[serde(default)]
  pub(crate) filters: Vec<DialogFilter>,
  pub(crate) default_path: Option<PathBuf>,
  #[serde(default)]
  pub(crate) multiple: bool,
  #[serde(default)]
  pub(crate) directory: bool,
  pub(crate) can_create_directories: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveDialogOptions {
  pub(crate) title: Option<String>,
  #[serde(default)]
  pub(crate) filters: Vec<DialogFilter>,
  pub(crate) default_path: Option<PathBuf>,
  pub(crate) can_create_directories: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub(crate) enum MessageButtonsOption {
  Preset(MessageButtonsPreset),
  YesNoCancelCustom { yes: String, no: String, cancel: String },
  OkCancelCustom { ok: String, cancel: String },
  OkCustom { ok: String },
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub(crate) enum MessageButtonsPreset {
  Ok,
  OkCancel,
  YesNo,
  YesNoCancel,
}

impl From<MessageButtonsOption> for MessageDialogButtons {
  fn from(value: MessageButtonsOption) -> Self {
    match value {
      MessageButtonsOption::Preset(MessageButtonsPreset::Ok) => Self::Ok,
      MessageButtonsOption::Preset(MessageButtonsPreset::OkCancel) => Self::OkCancel,
      MessageButtonsOption::Preset(MessageButtonsPreset::YesNo) => Self::YesNo,
      MessageButtonsOption::Preset(MessageButtonsPreset::YesNoCancel) => Self::YesNoCancel,
      MessageButtonsOption::OkCustom { ok } => Self::OkCustom(ok),
      MessageButtonsOption::OkCancelCustom { ok, cancel } => Self::OkCancelCustom(ok, cancel),
      MessageButtonsOption::YesNoCancelCustom { yes, no, cancel } => {
        Self::YesNoCancelCustom(yes, no, cancel)
      }
    }
  }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum OpenDialogResponse {
  Single(FilePath),
  Multiple(Vec<FilePath>),
}

/// Splits a `default_path` option into `(directory, file_name)`.
pub(crate) fn split_default_path(path: &Path, is_directory_picker: bool) -> (Option<&Path>, Option<&str>) {
  if is_directory_picker || path.is_dir() {
    return (Some(path), None);
  }
  let dir = path.parent().filter(|parent| !parent.as_os_str().is_empty());
  let file_name = path.file_name().and_then(|name| name.to_str());
  (dir, file_name)
}

fn configure_file_dialog<R: Runtime>(
  mut builder: FileDialogBuilder<R>,
  title: Option<String>,
  filters: Vec<DialogFilter>,
  default_path: Option<PathBuf>,
  can_create_directories: Option<bool>,
  is_directory_picker: bool,
) -> FileDialogBuilder<R> {
  if let Some(title) = title {
    builder = builder.set_title(title);
  }
  for filter in filters {
    let ext_refs: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
    builder = builder.add_filter(filter.name, &ext_refs);
  }
  if let Some(default_path) = default_path {
    let (dir, file_name) = split_default_path(&default_path, is_directory_picker);
    if let Some(dir) = dir {
      builder = builder.set_directory(dir);
    }
    if let Some(file_name) = file_name {
      builder = builder.set_file_name(file_name);
    }
  }
  if let Some(can) = can_create_directories {
    builder = builder.set_can_create_directories(can);
  }
  builder
}

fn build_message_dialog<R: Runtime>(
  webview: &Webview<R>,
  message: String,
  title: Option<String>,
  kind: Option<MessageDialogKind>,
  buttons: MessageDialogButtons,
) -> MessageDialogBuilder<R> {
  let window = webview.window();
  let mut builder = webview.dialog().message(message).parent(&window).buttons(buttons);
  if let Some(title) = title {
    builder = builder.title(title);
  }
  if let Some(kind) = kind {
    builder = builder.kind(kind);
  }
  builder
}

#[command(root = "crate")]
async fn open<R: Runtime>(
  webview: Webview<R>,
  options: OpenDialogOptions,
) -> crate::Result<Option<OpenDialogResponse>> {
  let window = webview.window();
  let builder = configure_file_dialog(
    webview.dialog().file().set_parent(&window),
    options.title,
    options.filters,
    options.default_path,
    options.can_create_directories,
    options.directory,
  );

  let response = match (options.directory, options.multiple) {
    (true, true) => builder
      .pick_folders_async()
      .await
      .map(OpenDialogResponse::Multiple),
    (true, false) => builder
      .pick_folder_async()
      .await
      .map(OpenDialogResponse::Single),
    (false, true) => builder
      .pick_files_async()
      .await
      .map(OpenDialogResponse::Multiple),
    (false, false) => builder
      .pick_file_async()
      .await
      .map(OpenDialogResponse::Single),
  };

  Ok(response)
}

#[command(root = "crate")]
async fn save<R: Runtime>(
  webview: Webview<R>,
  options: SaveDialogOptions,
) -> crate::Result<Option<FilePath>> {
  let window = webview.window();
  let builder = configure_file_dialog(
    webview.dialog().file().set_parent(&window),
    options.title,
    options.filters,
    options.default_path,
    options.can_create_directories,
    false,
  );

  Ok(builder.save_file_async().await)
}

#[command(root = "crate")]
async fn message<R: Runtime>(
  webview: Webview<R>,
  message: String,
  title: Option<String>,
  kind: Option<MessageDialogKind>,
  ok_button_label: Option<String>,
  cancel_button_label: Option<String>,
  buttons: Option<MessageButtonsOption>,
) -> crate::Result<MessageDialogResult> {
  let resolved_buttons = match buttons {
    Some(custom) => custom.into(),
    None => match (ok_button_label, cancel_button_label) {
      (Some(ok), Some(cancel)) => MessageDialogButtons::OkCancelCustom(ok, cancel),
      (Some(ok), None) => MessageDialogButtons::OkCustom(ok),
      (None, Some(cancel)) => MessageDialogButtons::OkCancelCustom("Ok".into(), cancel),
      (None, None) => MessageDialogButtons::Ok,
    },
  };

  let builder = build_message_dialog(&webview, message, title, kind, resolved_buttons);
  Ok(builder.show_async().await)
}

#[command(root = "crate")]
async fn ask<R: Runtime>(
  webview: Webview<R>,
  message: String,
  title: Option<String>,
  kind: Option<MessageDialogKind>,
  ok_button_label: Option<String>,
  cancel_button_label: Option<String>,
) -> crate::Result<bool> {
  let buttons = match (ok_button_label, cancel_button_label) {
    (Some(yes), Some(no)) => MessageDialogButtons::OkCancelCustom(yes, no),
    (Some(yes), None) => MessageDialogButtons::OkCancelCustom(yes, "No".into()),
    (None, Some(no)) => MessageDialogButtons::OkCancelCustom("Yes".into(), no),
    (None, None) => MessageDialogButtons::YesNo,
  };

  let builder = build_message_dialog(&webview, message, title, kind, buttons);
  Ok(builder.show_bool_async().await)
}

#[command(root = "crate")]
async fn confirm<R: Runtime>(
  webview: Webview<R>,
  message: String,
  title: Option<String>,
  kind: Option<MessageDialogKind>,
  ok_button_label: Option<String>,
  cancel_button_label: Option<String>,
) -> crate::Result<bool> {
  let buttons = match (ok_button_label, cancel_button_label) {
    (Some(ok), Some(cancel)) => MessageDialogButtons::OkCancelCustom(ok, cancel),
    (Some(ok), None) => MessageDialogButtons::OkCancelCustom(ok, "Cancel".into()),
    (None, Some(cancel)) => MessageDialogButtons::OkCancelCustom("Ok".into(), cancel),
    (None, None) => MessageDialogButtons::OkCancel,
  };

  let builder = build_message_dialog(&webview, message, title, kind, buttons);
  Ok(builder.show_bool_async().await)
}

/// Initializes the built-in `dialog` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("dialog")
    .invoke_handler(crate::generate_handler![
      #![plugin(dialog)]
      open,
      save,
      message,
      ask,
      confirm,
    ])
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn open_dialog_options_deserialize() {
    let json = serde_json::json!({
      "title": "Select Images",
      "multiple": true,
      "directory": false,
      "canCreateDirectories": true,
      "defaultPath": "/tmp/photos",
      "filters": [
        { "name": "Images", "extensions": ["png", "jpg"] }
      ]
    });

    let opts: OpenDialogOptions = serde_json::from_value(json).unwrap();
    assert_eq!(opts.title.as_deref(), Some("Select Images"));
    assert!(opts.multiple);
    assert!(!opts.directory);
    assert_eq!(opts.can_create_directories, Some(true));
    assert_eq!(opts.default_path, Some(PathBuf::from("/tmp/photos")));
    assert_eq!(
      opts.filters,
      vec![DialogFilter {
        name: "Images".into(),
        extensions: vec!["png".into(), "jpg".into()],
      }]
    );

    let minimal: OpenDialogOptions = serde_json::from_str("{}").unwrap();
    assert!(!minimal.multiple);
    assert!(!minimal.directory);
    assert!(minimal.filters.is_empty());
  }

  #[test]
  fn save_dialog_options_deserialize() {
    let json = serde_json::json!({
      "title": "Export Diagram",
      "defaultPath": "/tmp/diagram.svg",
      "filters": [
        { "name": "SVG", "extensions": ["svg"] }
      ]
    });

    let opts: SaveDialogOptions = serde_json::from_value(json).unwrap();
    assert_eq!(opts.title.as_deref(), Some("Export Diagram"));
    assert_eq!(opts.default_path, Some(PathBuf::from("/tmp/diagram.svg")));
    assert_eq!(opts.filters.len(), 1);
  }

  #[test]
  fn message_buttons_option_deserialize() {
    let preset: MessageButtonsOption = serde_json::from_str(r#""YesNoCancel""#).unwrap();
    assert_eq!(
      MessageDialogButtons::from(preset),
      MessageDialogButtons::YesNoCancel
    );

    let custom: MessageButtonsOption =
      serde_json::from_str(r#"{"ok":"Save","cancel":"Discard"}"#).unwrap();
    assert_eq!(
      MessageDialogButtons::from(custom),
      MessageDialogButtons::OkCancelCustom("Save".into(), "Discard".into())
    );
  }

  #[test]
  fn split_default_path_extracts_directory_and_file_name() {
    let (dir, name) = split_default_path(Path::new("/tmp/out/diagram.svg"), false);
    assert_eq!(dir, Some(Path::new("/tmp/out")));
    assert_eq!(name, Some("diagram.svg"));

    let (dir_only, name_only) = split_default_path(Path::new("diagram.svg"), false);
    assert_eq!(dir_only, None);
    assert_eq!(name_only, Some("diagram.svg"));

    let (picker_dir, picker_name) = split_default_path(Path::new("/tmp/workspace"), true);
    assert_eq!(picker_dir, Some(Path::new("/tmp/workspace")));
    assert_eq!(picker_name, None);
  }
}
