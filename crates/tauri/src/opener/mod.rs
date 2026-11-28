// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Open URLs and filesystem paths with the system's default or specified applications.

use std::{
  fmt,
  io,
  path::{Path, PathBuf},
};

use url::Url;

use crate::{AppHandle, Manager, Runtime};

/// Built-in IPC plugin commands and setup for the opener module.
pub mod plugin;

/// Schemes rejected by [`validate_url`] because they are inline script/data payloads rather than
/// external targets for OS launchers.
const DISALLOWED_URL_SCHEMES: &[&str] = &["javascript", "data", "vbscript"];

/// Validates and parses an external URL before passing it to the OS launcher.
pub(crate) fn validate_url(raw: &str) -> crate::Result<Url> {
  if raw.is_empty() || raw.contains('\0') {
    return Err(crate::Error::Io(io::Error::new(
      io::ErrorKind::InvalidInput,
      "URL must not be empty or contain NUL bytes",
    )));
  }

  let parsed = Url::parse(raw).map_err(crate::Error::InvalidUrl)?;
  if DISALLOWED_URL_SCHEMES.contains(&parsed.scheme()) {
    return Err(crate::Error::Io(io::Error::new(
      io::ErrorKind::InvalidInput,
      format!("refusing to open disallowed URL scheme `{}`", parsed.scheme()),
    )));
  }

  Ok(parsed)
}

/// Validates a filesystem path before passing it to the OS launcher.
pub(crate) fn validate_path(path: &str) -> crate::Result<&str> {
  if path.is_empty() || path.contains('\0') {
    return Err(crate::Error::Io(io::Error::new(
      io::ErrorKind::InvalidInput,
      "path must not be empty or contain NUL bytes",
    )));
  }
  Ok(path)
}

/// Validates an optional target application identifier/executable name.
pub(crate) fn validate_with_app(with: Option<String>) -> crate::Result<Option<String>> {
  match with {
    Some(app) => {
      if app.trim().is_empty() || app.contains('\0') {
        return Err(crate::Error::Io(io::Error::new(
          io::ErrorKind::InvalidInput,
          "application name must not be empty or contain NUL bytes",
        )));
      }
      Ok(Some(app))
    }
    None => Ok(None),
  }
}

/// Resolves and canonicalizes a path to reveal in the system file manager.
pub(crate) fn resolve_reveal_path(path: &Path) -> crate::Result<PathBuf> {
  let raw = path.as_os_str();
  if raw.is_empty() || raw.to_string_lossy().contains('\0') {
    return Err(crate::Error::Io(io::Error::new(
      io::ErrorKind::InvalidInput,
      "reveal path must not be empty or contain NUL bytes",
    )));
  }
  dunce::canonicalize(path).map_err(crate::Error::Io)
}

/// Entry point for opening URLs, files, and revealing items in the system file manager.
pub struct Opener<R: Runtime> {
  app: AppHandle<R>,
}

impl<R: Runtime> Clone for Opener<R> {
  fn clone(&self) -> Self {
    Self {
      app: self.app.clone(),
    }
  }
}

impl<R: Runtime> fmt::Debug for Opener<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Opener").finish_non_exhaustive()
  }
}

impl<R: Runtime> Opener<R> {
  /// Returns the [`AppHandle`] associated with this opener.
  pub fn app_handle(&self) -> &AppHandle<R> {
    &self.app
  }

  /// Opens `url` in the default browser or handler, or in the application named by `with`.
  pub fn open_url(
    &self,
    url: impl Into<String>,
    with: Option<impl Into<String>>,
  ) -> crate::Result<()> {
    let raw_url = url.into();
    let parsed = validate_url(&raw_url)?;
    let with = validate_with_app(with.map(Into::into))?;

    match with {
      Some(app) => open::with_detached(parsed.as_str(), app)?,
      None => open::that_detached(parsed.as_str())?,
    }
    Ok(())
  }

  /// Opens `path` with the default system application, or with the application named by `with`.
  pub fn open_path(
    &self,
    path: impl Into<String>,
    with: Option<impl Into<String>>,
  ) -> crate::Result<()> {
    let raw_path = path.into();
    validate_path(&raw_path)?;
    let with = validate_with_app(with.map(Into::into))?;

    match with {
      Some(app) => open::with_detached(&raw_path, app)?,
      None => open::that_detached(&raw_path)?,
    }
    Ok(())
  }

  /// Reveals `path` in the system file manager (Finder on macOS, Explorer on Windows).
  pub fn reveal_item_in_dir<P: AsRef<Path>>(&self, path: P) -> crate::Result<()> {
    let canonical = resolve_reveal_path(path.as_ref())?;
    reveal_canonical_path(&canonical)
  }
}

#[cfg(target_os = "macos")]
fn reveal_canonical_path(path: &Path) -> crate::Result<()> {
  let status = std::process::Command::new("/usr/bin/open")
    .arg("-R")
    .arg("--")
    .arg(path)
    .status()?;

  if !status.success() {
    return Err(crate::Error::Io(io::Error::other(format!(
      "failed to reveal `{}` in Finder (exit status: {status})",
      path.display()
    ))));
  }
  Ok(())
}

#[cfg(target_os = "windows")]
fn reveal_canonical_path(path: &Path) -> crate::Result<()> {
  use std::os::windows::process::CommandExt;

  let path_str = path.to_string_lossy();
  if path_str.contains('"') {
    return Err(crate::Error::Io(io::Error::new(
      io::ErrorKind::InvalidInput,
      "path contains invalid quote character for Windows Explorer",
    )));
  }

  // `explorer.exe` expects `/select,"<path>"` without extra escaping and frequently exits with 1
  // even when the window opens, so spawning it without checking exit code is intentional.
  std::process::Command::new("explorer.exe")
    .raw_arg(format!("/select,\"{path_str}\""))
    .spawn()?;

  Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn reveal_canonical_path(path: &Path) -> crate::Result<()> {
  let target = if path.is_dir() {
    path
  } else {
    path.parent().unwrap_or(path)
  };
  open::that_detached(target)?;
  Ok(())
}

/// Extension trait for accessing the native [`Opener`] from a Tauri [`Manager`].
pub trait OpenerExt<R: Runtime> {
  /// Returns the [`Opener`] API handle for this manager.
  fn opener(&self) -> Opener<R>;
}

impl<R: Runtime, T: Manager<R>> OpenerExt<R> for T {
  fn opener(&self) -> Opener<R> {
    Opener {
      app: self.app_handle().clone(),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn validate_url_accepts_standard_and_custom_schemes() {
    assert_eq!(
      validate_url("https://tauri.app/docs").unwrap().as_str(),
      "https://tauri.app/docs"
    );
    assert_eq!(
      validate_url("mailto:hello@example.com").unwrap().scheme(),
      "mailto"
    );
    assert_eq!(
      validate_url("vscode://file/tmp/a.rs").unwrap().scheme(),
      "vscode"
    );
  }

  #[test]
  fn validate_url_rejects_invalid_and_dangerous_inputs() {
    assert!(validate_url("").is_err());
    assert!(validate_url("not a url").is_err());
    assert!(validate_url("https://example.com/\0bad").is_err());
    assert!(validate_url("javascript:alert(1)").is_err());
    assert!(validate_url("data:text/html,hi").is_err());
    assert!(validate_url("vbscript:msgbox(1)").is_err());
  }

  #[test]
  fn validate_path_and_with_app_reject_empty_and_nul() {
    assert!(validate_path("/tmp/file.txt").is_ok());
    assert!(validate_path("").is_err());
    assert!(validate_path("/tmp/bad\0path").is_err());

    assert_eq!(validate_with_app(None).unwrap(), None);
    assert_eq!(
      validate_with_app(Some("Safari".into())).unwrap(),
      Some("Safari".into())
    );
    assert!(validate_with_app(Some("".into())).is_err());
    assert!(validate_with_app(Some("   ".into())).is_err());
    assert!(validate_with_app(Some("app\0".into())).is_err());
  }

  #[test]
  fn resolve_reveal_path_checks_existence_and_canonicalizes() {
    assert!(resolve_reveal_path(Path::new("")).is_err());
    assert!(resolve_reveal_path(Path::new("/definitely/missing/tauri_opener_test")).is_err());

    let temp_dir = std::env::temp_dir();
    let canonical = resolve_reveal_path(&temp_dir).unwrap();
    assert!(canonical.is_absolute());
  }
}
