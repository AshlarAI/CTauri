// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Application launch-at-login (autostart) management for macOS and Windows.

use std::{
  fmt,
  marker::PhantomData,
  path::{Path, PathBuf},
  sync::Mutex,
};

use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use serde::{Serialize, Serializer};

use crate::{
  AppHandle, Manager, Runtime,
  plugin::TauriPlugin,
};

/// Built-in plugin setup and IPC commands for autostart.
pub mod plugin;

/// Errors returned by autostart operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
  /// Underlying `auto-launch` crate error.
  #[error("auto-launch error: {0}")]
  AutoLaunch(#[from] auto_launch::Error),
  /// Underlying I/O error.
  #[error("I/O error: {0}")]
  Io(#[from] std::io::Error),
  /// Application path or name could not be represented or was empty.
  #[error("invalid application path: {}", .0.display())]
  InvalidPath(PathBuf),
  /// Application name cannot be empty.
  #[error("autostart application name cannot be empty")]
  EmptyAppName,
  /// Tauri runtime error.
  #[error(transparent)]
  Tauri(#[from] crate::Error),
}

impl Serialize for Error {
  fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
  where
    S: Serializer,
  {
    serializer.serialize_str(self.to_string().as_ref())
  }
}

impl From<Error> for crate::Error {
  fn from(error: Error) -> Self {
    crate::Error::Anyhow(anyhow::anyhow!(error))
  }
}

/// Result type for autostart operations.
pub type Result<T> = std::result::Result<T, Error>;

/// Strategy used by `auto-launch` on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MacosLauncher {
  /// Register a LaunchAgent plist in `~/Library/LaunchAgents`.
  #[default]
  LaunchAgent,
  /// Register a Login Item via AppleScript.
  AppleScript,
}

/// Configuration used to construct an `auto_launch::AutoLaunch` instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartConfig {
  /// Application name used for the LaunchAgent label or Windows Run registry entry.
  pub app_name: String,
  /// Resolved application path passed to `AutoLaunchBuilder`.
  pub app_path: String,
  /// Optional CLI arguments appended on auto-launch.
  pub args: Vec<String>,
  /// macOS launch strategy.
  pub macos_launcher: MacosLauncher,
}

impl AutostartConfig {
  /// Builds an [`AutoLaunch`] instance from this configuration.
  pub fn build_auto_launch(&self) -> Result<AutoLaunch> {
    if self.app_name.trim().is_empty() {
      return Err(Error::EmptyAppName);
    }
    if self.app_path.trim().is_empty() {
      return Err(Error::InvalidPath(PathBuf::from(&self.app_path)));
    }

    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name(&self.app_name);
    builder.set_app_path(&self.app_path);

    if !self.args.is_empty() {
      let arg_refs: Vec<&str> = self.args.iter().map(String::as_str).collect();
      builder.set_args(&arg_refs);
    }

    #[cfg(target_os = "macos")]
    {
      builder.set_use_launch_agent(matches!(self.macos_launcher, MacosLauncher::LaunchAgent));
    }

    Ok(builder.build()?)
  }
}

/// Resolves the target launch path from the current executable path.
///
/// On macOS with [`MacosLauncher::AppleScript`], when the executable lives inside
/// a `.app` bundle (`<Bundle>.app/Contents/MacOS/<bin>`), this resolves to `<Bundle>.app`.
pub(crate) fn resolve_app_path(exe_path: &Path, macos_launcher: MacosLauncher) -> PathBuf {
  let simplified = dunce::simplified(exe_path);

  #[cfg(target_os = "macos")]
  if macos_launcher == MacosLauncher::AppleScript
    && let Some(macos_dir) = simplified.parent()
    && macos_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
    && let Some(contents_dir) = macos_dir.parent()
    && contents_dir.file_name().and_then(|n| n.to_str()) == Some("Contents")
    && let Some(bundle_dir) = contents_dir.parent()
  {
    return bundle_dir.to_path_buf();
  }

  #[cfg(not(target_os = "macos"))]
  let _ = macos_launcher;

  simplified.to_path_buf()
}

/// Manages launch-at-login registration for the application.
pub struct AutoLaunchManager<R: Runtime> {
  config: AutostartConfig,
  instance: Mutex<Option<AutoLaunch>>,
  _runtime: PhantomData<fn() -> R>,
}

impl<R: Runtime> fmt::Debug for AutoLaunchManager<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("AutoLaunchManager")
      .field("config", &self.config)
      .finish_non_exhaustive()
  }
}

impl<R: Runtime> AutoLaunchManager<R> {
  pub(crate) fn new(config: AutostartConfig) -> Self {
    let initial = config.build_auto_launch().ok();
    Self {
      config,
      instance: Mutex::new(initial),
      _runtime: PhantomData,
    }
  }

  fn with_auto_launch<T, F>(&self, f: F) -> Result<T>
  where
    F: FnOnce(&AutoLaunch) -> std::result::Result<T, auto_launch::Error>,
  {
    let mut guard = self.instance.lock().unwrap();
    if guard.is_none() {
      *guard = Some(self.config.build_auto_launch()?);
    }
    let instance = guard.as_ref().expect("initialized above");
    Ok(f(instance)?)
  }

  /// Enables automatic launch at login.
  pub fn enable(&self) -> Result<()> {
    self.with_auto_launch(|auto| auto.enable())
  }

  /// Disables automatic launch at login.
  pub fn disable(&self) -> Result<()> {
    self.with_auto_launch(|auto| auto.disable())
  }

  /// Returns whether automatic launch at login is currently enabled.
  pub fn is_enabled(&self) -> Result<bool> {
    self.with_auto_launch(|auto| auto.is_enabled())
  }
}

/// Builder for configuring the `autostart` plugin.
#[derive(Debug, Clone, Default)]
pub struct Builder {
  app_name: Option<String>,
  macos_launcher: MacosLauncher,
  args: Vec<String>,
}

impl Builder {
  /// Creates a new [`Builder`] with default settings ([`MacosLauncher::LaunchAgent`], no arguments).
  pub fn new() -> Self {
    Self::default()
  }

  /// Overrides the application name used for autostart registration.
  #[must_use]
  pub fn app_name(mut self, app_name: impl Into<String>) -> Self {
    self.app_name = Some(app_name.into());
    self
  }

  /// Sets the macOS launch strategy.
  #[must_use]
  pub fn macos_launcher(mut self, macos_launcher: MacosLauncher) -> Self {
    self.macos_launcher = macos_launcher;
    self
  }

  /// Sets command-line arguments passed when the application auto-starts.
  #[must_use]
  pub fn args<I, S>(mut self, args: I) -> Self
  where
    I: IntoIterator<Item = S>,
    S: Into<String>,
  {
    self.args = args.into_iter().map(Into::into).collect();
    self
  }

  pub(crate) fn into_config<R: Runtime>(self, app: &AppHandle<R>) -> Result<AutostartConfig> {
    let app_name = self
      .app_name
      .unwrap_or_else(|| app.package_info().name.clone());
    let env = app
      .try_state::<tauri_utils::Env>()
      .map(|e| e.inner().clone())
      .unwrap_or_default();
    let exe_path = crate::process::current_binary(&env)?;
    let resolved_path = resolve_app_path(&exe_path, self.macos_launcher);
    let app_path = resolved_path
      .to_str()
      .ok_or_else(|| Error::InvalidPath(resolved_path.clone()))?
      .to_string();

    Ok(AutostartConfig {
      app_name,
      app_path,
      args: self.args,
      macos_launcher: self.macos_launcher,
    })
  }

  /// Builds the [`TauriPlugin`] for autostart management.
  pub fn build<R: Runtime>(self) -> TauriPlugin<R> {
    plugin::build_plugin(self)
  }
}

/// Extension trait adding [`AutostartExt::autostart`] to Tauri managers.
pub trait AutostartExt<R: Runtime> {
  /// Returns the autostart manager for this application.
  fn autostart(&self) -> &AutoLaunchManager<R>;
}

impl<R: Runtime, T: Manager<R>> AutostartExt<R> for T {
  fn autostart(&self) -> &AutoLaunchManager<R> {
    self.state::<AutoLaunchManager<R>>().inner()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn builder_defaults_and_overrides() {
    let builder = Builder::new();
    assert!(builder.app_name.is_none());
    assert_eq!(builder.macos_launcher, MacosLauncher::LaunchAgent);
    assert!(builder.args.is_empty());

    let configured = Builder::new()
      .app_name("Bricks")
      .macos_launcher(MacosLauncher::AppleScript)
      .args(["--hidden", "--autostart"]);
    assert_eq!(configured.app_name.as_deref(), Some("Bricks"));
    assert_eq!(configured.macos_launcher, MacosLauncher::AppleScript);
    assert_eq!(configured.args, vec!["--hidden", "--autostart"]);
  }

  #[test]
  fn config_builds_auto_launch() {
    let config = AutostartConfig {
      app_name: "BricksTest".to_string(),
      app_path: "/Applications/Bricks.app/Contents/MacOS/bricks".to_string(),
      args: vec!["--minimized".to_string()],
      macos_launcher: MacosLauncher::LaunchAgent,
    };

    assert!(config.build_auto_launch().is_ok());

    let missing_name = AutostartConfig {
      app_name: String::new(),
      app_path: "/Applications/Bricks.app/Contents/MacOS/bricks".to_string(),
      args: Vec::new(),
      macos_launcher: MacosLauncher::LaunchAgent,
    };
    assert!(missing_name.build_auto_launch().is_err());

    let missing_path = AutostartConfig {
      app_name: "BricksTest".to_string(),
      app_path: String::new(),
      args: Vec::new(),
      macos_launcher: MacosLauncher::LaunchAgent,
    };
    assert!(missing_path.build_auto_launch().is_err());
  }

  #[test]
  fn resolve_app_path_behavior() {
    let bundle_exe = Path::new("/Applications/Bricks.app/Contents/MacOS/bricks");
    assert_eq!(
      resolve_app_path(bundle_exe, MacosLauncher::LaunchAgent),
      PathBuf::from("/Applications/Bricks.app/Contents/MacOS/bricks")
    );

    #[cfg(target_os = "macos")]
    assert_eq!(
      resolve_app_path(bundle_exe, MacosLauncher::AppleScript),
      PathBuf::from("/Applications/Bricks.app")
    );
  }
}
