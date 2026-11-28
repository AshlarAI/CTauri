// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Native system file and message dialogs.

use std::{
  fmt,
  path::{Path, PathBuf},
};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{AppHandle, Manager, Runtime};

/// Built-in IPC plugin commands and setup for native dialogs.
pub mod plugin;

/// A file path or URL returned by a native file dialog.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FilePath {
  /// A local filesystem path.
  Path(PathBuf),
  /// A URL (for example a `file://` URI).
  Url(Url),
}

impl FilePath {
  /// Converts this [`FilePath`] into a [`PathBuf`].
  ///
  /// For [`FilePath::Url`], only `file://` URLs can be converted to a local filesystem path;
  /// other URL schemes return an [`std::io::Error`].
  pub fn into_path(self) -> std::io::Result<PathBuf> {
    match self {
      Self::Path(path) => Ok(path),
      Self::Url(url) => url.to_file_path().map_err(|()| {
        std::io::Error::new(
          std::io::ErrorKind::InvalidInput,
          format!("cannot convert URL `{url}` to a local filesystem path"),
        )
      }),
    }
  }

  /// Returns a reference to the underlying [`Path`] if this value is [`FilePath::Path`].
  pub fn as_path(&self) -> Option<&Path> {
    match self {
      Self::Path(path) => Some(path.as_path()),
      Self::Url(_) => None,
    }
  }
}

impl fmt::Display for FilePath {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Path(path) => path.display().fmt(f),
      Self::Url(url) => url.fmt(f),
    }
  }
}

impl From<PathBuf> for FilePath {
  fn from(path: PathBuf) -> Self {
    Self::Path(path)
  }
}

impl From<&Path> for FilePath {
  fn from(path: &Path) -> Self {
    Self::Path(path.to_path_buf())
  }
}

impl From<Url> for FilePath {
  fn from(url: Url) -> Self {
    Self::Url(url)
  }
}

impl Serialize for FilePath {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Path(path) => path.serialize(serializer),
      Self::Url(url) => url.serialize(serializer),
    }
  }
}

impl<'de> Deserialize<'de> for FilePath {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let raw = String::deserialize(deserializer)?;
    // Require `://` so Windows drive paths like `C:\foo` are not parsed as `c:` URLs.
    if raw.contains("://") {
      if let Ok(url) = Url::parse(&raw) {
        return Ok(Self::Url(url));
      }
    }
    Ok(Self::Path(PathBuf::from(raw)))
  }
}

/// Normalizes a single file extension filter entry (for example `.png` or `*.png` -> `png`).
pub(crate) fn normalize_extension(ext: &str) -> &str {
  let trimmed = ext.trim();
  let without_glob = trimmed.strip_prefix("*.").unwrap_or(trimmed);
  without_glob.trim_start_matches('.')
}

/// Normalizes a slice of file extension strings, dropping empty entries.
pub(crate) fn normalize_filter_extensions(extensions: &[&str]) -> Vec<String> {
  extensions
    .iter()
    .map(|ext| normalize_extension(ext))
    .filter(|ext| !ext.is_empty())
    .map(str::to_string)
    .collect()
}

/// Entry point for creating native file and message dialogs.
pub struct Dialog<R: Runtime> {
  app: AppHandle<R>,
}

impl<R: Runtime> Clone for Dialog<R> {
  fn clone(&self) -> Self {
    Self {
      app: self.app.clone(),
    }
  }
}

impl<R: Runtime> fmt::Debug for Dialog<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Dialog").finish_non_exhaustive()
  }
}

impl<R: Runtime> Dialog<R> {
  /// Returns the [`AppHandle`] associated with this dialog manager.
  pub fn app_handle(&self) -> &AppHandle<R> {
    &self.app
  }

  /// Creates a new [`FileDialogBuilder`].
  pub fn file(&self) -> FileDialogBuilder<R> {
    FileDialogBuilder::new(self.clone())
  }

  /// Creates a new [`MessageDialogBuilder`] with the given message body.
  pub fn message(&self, message: impl Into<String>) -> MessageDialogBuilder<R> {
    MessageDialogBuilder::new(self.clone(), message)
  }
}

/// Extension trait for accessing native dialogs from a Tauri [`Manager`].
pub trait DialogExt<R: Runtime> {
  /// Returns the [`Dialog`] API handle for this manager.
  fn dialog(&self) -> Dialog<R>;
}

impl<R: Runtime, T: Manager<R>> DialogExt<R> for T {
  fn dialog(&self) -> Dialog<R> {
    Dialog {
      app: self.app_handle().clone(),
    }
  }
}

/// Builder for native open/save file and folder dialogs.
pub struct FileDialogBuilder<R: Runtime> {
  app: AppHandle<R>,
  file_dialog: rfd::FileDialog,
  async_file_dialog: rfd::AsyncFileDialog,
}

impl<R: Runtime> Clone for FileDialogBuilder<R> {
  fn clone(&self) -> Self {
    Self {
      app: self.app.clone(),
      file_dialog: self.file_dialog.clone(),
      async_file_dialog: self.async_file_dialog.clone(),
    }
  }
}

impl<R: Runtime> fmt::Debug for FileDialogBuilder<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("FileDialogBuilder")
      .field("file_dialog", &self.file_dialog)
      .finish_non_exhaustive()
  }
}

impl<R: Runtime> FileDialogBuilder<R> {
  /// Creates a new [`FileDialogBuilder`].
  pub fn new(dialog: Dialog<R>) -> Self {
    Self {
      app: dialog.app,
      file_dialog: rfd::FileDialog::new(),
      async_file_dialog: rfd::AsyncFileDialog::new(),
    }
  }

  /// Returns the [`AppHandle`] associated with this builder.
  pub fn app_handle(&self) -> &AppHandle<R> {
    &self.app
  }

  /// Sets the title of the file dialog.
  pub fn set_title(mut self, title: impl Into<String>) -> Self {
    let title = title.into();
    self.file_dialog = self.file_dialog.set_title(&title);
    self.async_file_dialog = self.async_file_dialog.set_title(title);
    self
  }

  /// Sets the initial file name in the file dialog.
  pub fn set_file_name(mut self, file_name: impl Into<String>) -> Self {
    let file_name = file_name.into();
    self.file_dialog = self.file_dialog.set_file_name(&file_name);
    self.async_file_dialog = self.async_file_dialog.set_file_name(file_name);
    self
  }

  /// Sets the starting directory of the file dialog.
  pub fn set_directory<P: AsRef<Path>>(mut self, directory: P) -> Self {
    let directory = directory.as_ref();
    self.file_dialog = self.file_dialog.set_directory(directory);
    self.async_file_dialog = self.async_file_dialog.set_directory(directory);
    self
  }

  /// Adds a file extension filter to the dialog.
  ///
  /// Extensions may be provided with or without a leading `.` or `*.` prefix.
  pub fn add_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
    let name = name.into();
    let normalized = normalize_filter_extensions(extensions);
    self.file_dialog = self.file_dialog.add_filter(&name, &normalized);
    self.async_file_dialog = self.async_file_dialog.add_filter(name, &normalized);
    self
  }

  /// Sets the parent window for modal presentation.
  pub fn set_parent<W: HasWindowHandle + HasDisplayHandle>(mut self, parent: &W) -> Self {
    self.file_dialog = self.file_dialog.set_parent(parent);
    self.async_file_dialog = self.async_file_dialog.set_parent(parent);
    self
  }

  /// Controls whether the user can create new directories from the dialog (supported on macOS).
  pub fn set_can_create_directories(mut self, can: bool) -> Self {
    self.file_dialog = self.file_dialog.set_can_create_directories(can);
    self.async_file_dialog = self.async_file_dialog.set_can_create_directories(can);
    self
  }

  /// Opens a single-file picker dialog asynchronously and delivers the result to `f`.
  pub fn pick_file<F: FnOnce(Option<FilePath>) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let picked = self.pick_file_async().await;
      f(picked);
    });
  }

  /// Opens a multi-file picker dialog asynchronously and delivers the result to `f`.
  pub fn pick_files<F: FnOnce(Option<Vec<FilePath>>) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let picked = self.pick_files_async().await;
      f(picked);
    });
  }

  /// Opens a single-folder picker dialog asynchronously and delivers the result to `f`.
  pub fn pick_folder<F: FnOnce(Option<FilePath>) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let picked = self.pick_folder_async().await;
      f(picked);
    });
  }

  /// Opens a multi-folder picker dialog asynchronously and delivers the result to `f`.
  pub fn pick_folders<F: FnOnce(Option<Vec<FilePath>>) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let picked = self.pick_folders_async().await;
      f(picked);
    });
  }

  /// Opens a save-file dialog asynchronously and delivers the result to `f`.
  pub fn save_file<F: FnOnce(Option<FilePath>) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let picked = self.save_file_async().await;
      f(picked);
    });
  }

  /// Opens a single-file picker dialog synchronously and returns the selected file, if any.
  pub fn blocking_pick_file(self) -> Option<FilePath> {
    self.file_dialog.pick_file().map(FilePath::from)
  }

  /// Opens a multi-file picker dialog synchronously and returns the selected files, if any.
  pub fn blocking_pick_files(self) -> Option<Vec<FilePath>> {
    self
      .file_dialog
      .pick_files()
      .map(|paths| paths.into_iter().map(FilePath::from).collect())
  }

  /// Opens a single-folder picker dialog synchronously and returns the selected folder, if any.
  pub fn blocking_pick_folder(self) -> Option<FilePath> {
    self.file_dialog.pick_folder().map(FilePath::from)
  }

  /// Opens a multi-folder picker dialog synchronously and returns the selected folders, if any.
  pub fn blocking_pick_folders(self) -> Option<Vec<FilePath>> {
    self
      .file_dialog
      .pick_folders()
      .map(|paths| paths.into_iter().map(FilePath::from).collect())
  }

  /// Opens a save-file dialog synchronously and returns the chosen path, if any.
  pub fn blocking_save_file(self) -> Option<FilePath> {
    self.file_dialog.save_file().map(FilePath::from)
  }

  pub(crate) async fn pick_file_async(self) -> Option<FilePath> {
    self
      .async_file_dialog
      .pick_file()
      .await
      .map(|handle| FilePath::from(handle.path().to_path_buf()))
  }

  pub(crate) async fn pick_files_async(self) -> Option<Vec<FilePath>> {
    self
      .async_file_dialog
      .pick_files()
      .await
      .map(|handles| {
        handles
          .into_iter()
          .map(|handle| FilePath::from(handle.path().to_path_buf()))
          .collect()
      })
  }

  pub(crate) async fn pick_folder_async(self) -> Option<FilePath> {
    self
      .async_file_dialog
      .pick_folder()
      .await
      .map(|handle| FilePath::from(handle.path().to_path_buf()))
  }

  pub(crate) async fn pick_folders_async(self) -> Option<Vec<FilePath>> {
    self
      .async_file_dialog
      .pick_folders()
      .await
      .map(|handles| {
        handles
          .into_iter()
          .map(|handle| FilePath::from(handle.path().to_path_buf()))
          .collect()
      })
  }

  pub(crate) async fn save_file_async(self) -> Option<FilePath> {
    self
      .async_file_dialog
      .save_file()
      .await
      .map(|handle| FilePath::from(handle.path().to_path_buf()))
  }
}

/// Severity level for a native message dialog.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageDialogKind {
  /// Informational message.
  #[default]
  Info,
  /// Warning message.
  Warning,
  /// Error message.
  Error,
}

impl From<MessageDialogKind> for rfd::MessageLevel {
  fn from(kind: MessageDialogKind) -> Self {
    match kind {
      MessageDialogKind::Info => Self::Info,
      MessageDialogKind::Warning => Self::Warning,
      MessageDialogKind::Error => Self::Error,
    }
  }
}

/// Button configuration for a native message dialog.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum MessageDialogButtons {
  /// A single `Ok` button.
  #[default]
  Ok,
  /// `Ok` and `Cancel` buttons.
  OkCancel,
  /// `Yes` and `No` buttons.
  YesNo,
  /// `Yes`, `No`, and `Cancel` buttons.
  YesNoCancel,
  /// A single custom button label.
  OkCustom(String),
  /// Custom `Ok` and `Cancel` button labels.
  OkCancelCustom(String, String),
  /// Custom `Yes`, `No`, and `Cancel` button labels.
  YesNoCancelCustom(String, String, String),
}

impl MessageDialogButtons {
  fn positive_custom_label(&self) -> Option<&str> {
    match self {
      Self::OkCustom(ok) | Self::OkCancelCustom(ok, _) => Some(ok.as_str()),
      Self::YesNoCancelCustom(yes, _, _) => Some(yes.as_str()),
      _ => None,
    }
  }
}

impl From<MessageDialogButtons> for rfd::MessageButtons {
  fn from(buttons: MessageDialogButtons) -> Self {
    match buttons {
      MessageDialogButtons::Ok => Self::Ok,
      MessageDialogButtons::OkCancel => Self::OkCancel,
      MessageDialogButtons::YesNo => Self::YesNo,
      MessageDialogButtons::YesNoCancel => Self::YesNoCancel,
      MessageDialogButtons::OkCustom(ok) => Self::OkCustom(ok),
      MessageDialogButtons::OkCancelCustom(ok, cancel) => Self::OkCancelCustom(ok, cancel),
      MessageDialogButtons::YesNoCancelCustom(yes, no, cancel) => {
        Self::YesNoCancelCustom(yes, no, cancel)
      }
    }
  }
}

/// Button chosen by the user in a native message dialog.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum MessageDialogResult {
  /// The `Yes` button was clicked.
  Yes,
  /// The `No` button was clicked.
  No,
  /// The `Ok` button was clicked.
  Ok,
  /// The `Cancel` button was clicked or the dialog was dismissed.
  #[default]
  Cancel,
  /// A custom button label was clicked.
  Custom(String),
}

impl MessageDialogResult {
  /// Returns `true` if the result represents an affirmative response (`Yes`, `Ok`, or matching `positive_label`).
  pub(crate) fn is_positive(&self, positive_label: Option<&str>) -> bool {
    match self {
      Self::Yes | Self::Ok => true,
      Self::No | Self::Cancel => false,
      Self::Custom(label) => positive_label.is_some_and(|expected| expected == label),
    }
  }
}

impl From<rfd::MessageDialogResult> for MessageDialogResult {
  fn from(result: rfd::MessageDialogResult) -> Self {
    match result {
      rfd::MessageDialogResult::Yes => Self::Yes,
      rfd::MessageDialogResult::No => Self::No,
      rfd::MessageDialogResult::Ok => Self::Ok,
      rfd::MessageDialogResult::Cancel => Self::Cancel,
      rfd::MessageDialogResult::Custom(label) => Self::Custom(label),
    }
  }
}

impl fmt::Display for MessageDialogResult {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Yes => f.write_str("Yes"),
      Self::No => f.write_str("No"),
      Self::Ok => f.write_str("Ok"),
      Self::Cancel => f.write_str("Cancel"),
      Self::Custom(label) => f.write_str(label),
    }
  }
}

impl Serialize for MessageDialogResult {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Yes => serializer.serialize_str("Yes"),
      Self::No => serializer.serialize_str("No"),
      Self::Ok => serializer.serialize_str("Ok"),
      Self::Cancel => serializer.serialize_str("Cancel"),
      Self::Custom(label) => serializer.serialize_str(label),
    }
  }
}

impl<'de> Deserialize<'de> for MessageDialogResult {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let label = String::deserialize(deserializer)?;
    Ok(match label.as_str() {
      "Yes" => Self::Yes,
      "No" => Self::No,
      "Ok" => Self::Ok,
      "Cancel" => Self::Cancel,
      _ => Self::Custom(label),
    })
  }
}

/// Builder for native message, confirmation, and prompt dialogs.
pub struct MessageDialogBuilder<R: Runtime> {
  app: AppHandle<R>,
  dialog: rfd::MessageDialog,
  async_dialog: rfd::AsyncMessageDialog,
  positive_custom_label: Option<String>,
}

impl<R: Runtime> Clone for MessageDialogBuilder<R> {
  fn clone(&self) -> Self {
    Self {
      app: self.app.clone(),
      dialog: self.dialog.clone(),
      async_dialog: self.async_dialog.clone(),
      positive_custom_label: self.positive_custom_label.clone(),
    }
  }
}

impl<R: Runtime> fmt::Debug for MessageDialogBuilder<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("MessageDialogBuilder")
      .field("dialog", &self.dialog)
      .finish_non_exhaustive()
  }
}

impl<R: Runtime> MessageDialogBuilder<R> {
  /// Creates a new [`MessageDialogBuilder`] with the given message body.
  pub fn new(dialog: Dialog<R>, message: impl Into<String>) -> Self {
    let default_title = dialog.app.package_info().name.clone();
    let message = message.into();
    let sync_dialog = rfd::MessageDialog::new()
      .set_title(&default_title)
      .set_description(&message);
    let async_dialog = rfd::AsyncMessageDialog::new()
      .set_title(default_title)
      .set_description(message);

    Self {
      app: dialog.app,
      dialog: sync_dialog,
      async_dialog,
      positive_custom_label: None,
    }
  }

  /// Returns the [`AppHandle`] associated with this builder.
  pub fn app_handle(&self) -> &AppHandle<R> {
    &self.app
  }

  /// Sets the title of the message dialog.
  pub fn title(mut self, title: impl Into<String>) -> Self {
    let title = title.into();
    self.dialog = self.dialog.set_title(&title);
    self.async_dialog = self.async_dialog.set_title(title);
    self
  }

  /// Sets the severity icon/kind of the message dialog.
  pub fn kind(mut self, kind: MessageDialogKind) -> Self {
    let level: rfd::MessageLevel = kind.into();
    self.dialog = self.dialog.set_level(level);
    self.async_dialog = self.async_dialog.set_level(level);
    self
  }

  /// Sets the buttons displayed in the message dialog.
  pub fn buttons(mut self, buttons: MessageDialogButtons) -> Self {
    self.positive_custom_label = buttons.positive_custom_label().map(str::to_string);
    let rfd_buttons: rfd::MessageButtons = buttons.into();
    self.dialog = self.dialog.set_buttons(rfd_buttons.clone());
    self.async_dialog = self.async_dialog.set_buttons(rfd_buttons);
    self
  }

  /// Sets the parent window for modal presentation.
  pub fn parent<W: HasWindowHandle + HasDisplayHandle>(mut self, parent: &W) -> Self {
    self.dialog = self.dialog.set_parent(parent);
    self.async_dialog = self.async_dialog.set_parent(parent);
    self
  }

  /// Alias for [`Self::parent`] to match [`FileDialogBuilder::set_parent`].
  pub fn set_parent<W: HasWindowHandle + HasDisplayHandle>(self, parent: &W) -> Self {
    self.parent(parent)
  }

  /// Displays the message dialog asynchronously and passes `true` for affirmative actions to `f`.
  pub fn show<F: FnOnce(bool) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let positive_label = self.positive_custom_label.clone();
      let result = self.show_async().await;
      f(result.is_positive(positive_label.as_deref()));
    });
  }

  /// Displays the message dialog asynchronously and passes the [`MessageDialogResult`] to `f`.
  pub fn show_with_result<F: FnOnce(MessageDialogResult) + Send + 'static>(self, f: F) {
    crate::async_runtime::spawn(async move {
      let result = self.show_async().await;
      f(result);
    });
  }

  /// Displays the message dialog synchronously and returns `true` for affirmative actions.
  pub fn blocking_show(self) -> bool {
    let positive_label = self.positive_custom_label.clone();
    let result = self.blocking_show_with_result();
    result.is_positive(positive_label.as_deref())
  }

  /// Displays the message dialog synchronously and returns the [`MessageDialogResult`].
  pub fn blocking_show_with_result(self) -> MessageDialogResult {
    self.dialog.show().into()
  }

  pub(crate) async fn show_async(self) -> MessageDialogResult {
    self.async_dialog.show().await.into()
  }

  pub(crate) async fn show_bool_async(self) -> bool {
    let positive_label = self.positive_custom_label.clone();
    let result = self.show_async().await;
    result.is_positive(positive_label.as_deref())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn file_path_from_path_buf_and_into_path() {
    let path = PathBuf::from("/tmp/example.txt");
    let fp = FilePath::from(path.clone());
    assert_eq!(fp.as_path(), Some(path.as_path()));
    assert_eq!(fp.to_string(), "/tmp/example.txt");
    assert_eq!(fp.into_path().unwrap(), path);
  }

  #[test]
  fn file_path_from_url_and_into_path() {
    let file_url = Url::parse("file:///tmp/example.txt").unwrap();
    let fp = FilePath::from(file_url.clone());
    assert_eq!(fp.as_path(), None);
    assert_eq!(fp.to_string(), "file:///tmp/example.txt");
    assert_eq!(fp.into_path().unwrap(), PathBuf::from("/tmp/example.txt"));

    let http_url = Url::parse("https://example.com/file.txt").unwrap();
    let http_fp = FilePath::from(http_url);
    assert!(http_fp.as_path().is_none());
    assert!(http_fp.into_path().is_err());
  }

  #[test]
  fn file_path_serde_roundtrip_preserves_windows_and_posix_paths() {
    let posix = FilePath::Path(PathBuf::from("/Users/test/doc.md"));
    let json = serde_json::to_string(&posix).unwrap();
    assert_eq!(json, "\"/Users/test/doc.md\"");
    assert_eq!(serde_json::from_str::<FilePath>(&json).unwrap(), posix);

    let windows_raw = r#""C:\\Users\\test\\doc.md""#;
    let parsed_win: FilePath = serde_json::from_str(windows_raw).unwrap();
    assert_eq!(
      parsed_win,
      FilePath::Path(PathBuf::from(r"C:\Users\test\doc.md"))
    );

    let url_raw = r#""file:///Users/test/doc.md""#;
    let parsed_url: FilePath = serde_json::from_str(url_raw).unwrap();
    assert!(matches!(parsed_url, FilePath::Url(_)));
  }

  #[test]
  fn normalize_filter_extensions_strips_prefixes_and_empties() {
    assert_eq!(normalize_extension("png"), "png");
    assert_eq!(normalize_extension(".png"), "png");
    assert_eq!(normalize_extension("*.png"), "png");
    assert_eq!(normalize_extension("  ..svg "), "svg");
    assert_eq!(normalize_extension(""), "");

    let normalized = normalize_filter_extensions(&[".png", " *.jpg ", "", ".", "tar.gz"]);
    assert_eq!(normalized, vec!["png", "jpg", "tar.gz"]);
  }

  #[test]
  fn message_dialog_result_serde_and_positive_check() {
    assert_eq!(
      serde_json::to_string(&MessageDialogResult::Ok).unwrap(),
      "\"Ok\""
    );
    assert_eq!(
      serde_json::to_string(&MessageDialogResult::Custom("Save".into())).unwrap(),
      "\"Save\""
    );
    assert_eq!(
      serde_json::from_str::<MessageDialogResult>("\"Yes\"").unwrap(),
      MessageDialogResult::Yes
    );
    assert_eq!(
      serde_json::from_str::<MessageDialogResult>("\"Discard\"").unwrap(),
      MessageDialogResult::Custom("Discard".into())
    );

    assert!(MessageDialogResult::Ok.is_positive(None));
    assert!(MessageDialogResult::Yes.is_positive(None));
    assert!(!MessageDialogResult::No.is_positive(None));
    assert!(!MessageDialogResult::Cancel.is_positive(None));
    assert!(MessageDialogResult::Custom("Save".into()).is_positive(Some("Save")));
    assert!(!MessageDialogResult::Custom("Discard".into()).is_positive(Some("Save")));
  }
}
