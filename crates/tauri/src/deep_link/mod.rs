// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Deep link registration, startup URL tracking, and runtime URL open events.

use std::{
  ffi::OsString,
  fmt,
  sync::{Arc, Mutex},
};

use serde::{Serialize, Serializer};
pub use url::Url;

use crate::{AppHandle, Emitter, Manager, Runtime};

/// Built-in plugin setup and IPC commands for deep links.
pub mod plugin;

/// Event name emitted to the frontend when the application receives deep link URLs.
pub const EVENT_NAME: &str = "deep-link://new-url";

type OpenUrlCallback = dyn Fn(OpenUrlEvent) + Send + Sync + 'static;

/// Errors returned by deep link operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
  /// The URL scheme string failed RFC 3986 validation.
  #[error("invalid URL scheme `{0}`: {1}")]
  InvalidScheme(String, String),
  /// Failed to parse a URL.
  #[error("invalid URL: {0}")]
  InvalidUrl(#[from] url::ParseError),
  /// The operation is not supported on the current platform.
  #[error("unsupported platform: {0}")]
  UnsupportedPlatform(&'static str),
  /// Underlying I/O or Windows registry error.
  #[error("I/O error: {0}")]
  Io(#[from] std::io::Error),
  /// Failed to parse macOS `Info.plist`.
  #[cfg(target_os = "macos")]
  #[error("plist error: {0}")]
  Plist(#[from] plist::Error),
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

/// Result type for deep link operations.
pub type Result<T> = std::result::Result<T, Error>;

/// Event payload delivered to [`DeepLink::on_open_url`] callbacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenUrlEvent {
  urls: Vec<Url>,
}

impl OpenUrlEvent {
  /// Creates a new [`OpenUrlEvent`].
  pub fn new(urls: Vec<Url>) -> Self {
    Self { urls }
  }

  /// Returns the opened URLs as a slice.
  pub fn urls(&self) -> &[Url] {
    &self.urls
  }

  /// Consumes the event and returns the opened URLs.
  pub fn into_urls(self) -> Vec<Url> {
    self.urls
  }
}

/// Validates and normalizes a URL scheme name according to RFC 3986.
///
/// A valid scheme starts with an ASCII letter followed by ASCII letters,
/// digits, `+`, `-`, or `.`, and is normalized to lowercase.
pub fn validate_scheme(scheme: &str) -> Result<String> {
  let trimmed = scheme.trim();
  if trimmed.is_empty() {
    return Err(Error::InvalidScheme(
      scheme.to_string(),
      "scheme cannot be empty".to_string(),
    ));
  }

  let mut chars = trimmed.chars();
  let first = chars.next().unwrap();
  if !first.is_ascii_alphabetic() {
    return Err(Error::InvalidScheme(
      scheme.to_string(),
      "scheme must start with an ASCII letter".to_string(),
    ));
  }

  if !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
    return Err(Error::InvalidScheme(
      scheme.to_string(),
      "scheme may only contain ASCII letters, digits, `+`, `-`, or `.`".to_string(),
    ));
  }

  Ok(trimmed.to_ascii_lowercase())
}

/// Extracts valid URLs matching any of `schemes` from raw command-line arguments.
pub(crate) fn extract_urls_from_args(args: &[OsString], schemes: &[String]) -> Vec<Url> {
  if schemes.is_empty() {
    return Vec::new();
  }

  let normalized_schemes: Vec<String> = schemes
    .iter()
    .filter_map(|s| validate_scheme(s).ok())
    .collect();

  args
    .iter()
    .filter_map(|arg| arg.to_str())
    .filter_map(|arg| Url::parse(arg).ok())
    .filter(|url| {
      normalized_schemes
        .iter()
        .any(|scheme| url.scheme().eq_ignore_ascii_case(scheme))
    })
    .collect()
}

/// Shared deep link URL state and listener registry.
#[derive(Default)]
struct DeepLinkState {
  current: Mutex<Option<Vec<Url>>>,
  listeners: Mutex<Vec<Arc<OpenUrlCallback>>>,
}

impl DeepLinkState {
  fn get_current(&self) -> Option<Vec<Url>> {
    self.current.lock().unwrap().clone()
  }

  fn set_current(&self, urls: Vec<Url>) {
    if !urls.is_empty() {
      *self.current.lock().unwrap() = Some(urls);
    }
  }

  fn add_listener<F>(&self, cb: F)
  where
    F: Fn(OpenUrlEvent) + Send + Sync + 'static,
  {
    self.listeners.lock().unwrap().push(Arc::new(cb));
  }

  fn notify_listeners(&self, urls: &[Url]) {
    let listeners: Vec<Arc<OpenUrlCallback>> = {
      let guard = self.listeners.lock().unwrap();
      guard.iter().map(Arc::clone).collect()
    };

    let event = OpenUrlEvent::new(urls.to_vec());
    for listener in listeners {
      listener(event.clone());
    }
  }
}

/// Manages deep link URL tracking, listeners, and scheme registration.
pub struct DeepLink<R: Runtime> {
  app_handle: AppHandle<R>,
  state: DeepLinkState,
}

impl<R: Runtime> fmt::Debug for DeepLink<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("DeepLink").finish_non_exhaustive()
  }
}

impl<R: Runtime> DeepLink<R> {
  pub(crate) fn new(app_handle: AppHandle<R>) -> Self {
    Self {
      app_handle,
      state: DeepLinkState::default(),
    }
  }

  /// Returns the latest deep link URLs received by the application, if any.
  pub fn get_current(&self) -> Result<Option<Vec<Url>>> {
    Ok(self.state.get_current())
  }

  /// Registers a callback invoked whenever the application receives deep link URLs.
  pub fn on_open_url<F>(&self, cb: F)
  where
    F: Fn(OpenUrlEvent) + Send + Sync + 'static,
  {
    self.state.add_listener(cb);
  }

  /// Registers a custom URL scheme for the current executable in the Windows registry.
  ///
  /// Writes `HKCU\Software\Classes\<scheme>` on Windows. On macOS, URL schemes are
  /// declared in `Info.plist` and runtime registration returns [`Error::UnsupportedPlatform`].
  pub fn register(&self, scheme: &str) -> Result<()> {
    let scheme = validate_scheme(scheme)?;
    self.register_platform(&scheme)
  }

  /// Checks whether the given custom URL scheme is registered for this application.
  ///
  /// On Windows this checks `HKCU\Software\Classes\<scheme>\shell\open\command`.
  /// On macOS this inspects `CFBundleURLTypes` in the bundle `Info.plist`.
  pub fn is_registered(&self, scheme: &str) -> Result<bool> {
    let scheme = validate_scheme(scheme)?;
    self.is_registered_platform(&scheme)
  }

  pub(crate) fn record_initial_urls(&self, urls: Vec<Url>) {
    self.state.set_current(urls);
  }

  pub(crate) fn handle_opened_urls(&self, urls: Vec<Url>) {
    if urls.is_empty() {
      return;
    }

    self.state.set_current(urls.clone());
    let _ = self.app_handle.emit(EVENT_NAME, &urls);
    self.state.notify_listeners(&urls);
  }

  #[cfg(target_os = "windows")]
  fn register_platform(&self, scheme: &str) -> Result<()> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let exe_path = crate::process::current_binary(&self.app_handle.env())?;
    let exe = dunce::simplified(&exe_path).to_string_lossy();
    let app_name = &self.app_handle.package_info().name;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let base_path = format!("Software\\Classes\\{scheme}");
    let (scheme_key, _) = hkcu.create_subkey(&base_path)?;
    scheme_key.set_value("", &format!("URL:{app_name} Protocol"))?;
    scheme_key.set_value("URL Protocol", &"")?;

    let (icon_key, _) = hkcu.create_subkey(format!("{base_path}\\DefaultIcon"))?;
    icon_key.set_value("", &format!("\"{exe}\",0"))?;

    let (cmd_key, _) = hkcu.create_subkey(format!("{base_path}\\shell\\open\\command"))?;
    cmd_key.set_value("", &format!("\"{exe}\" \"%1\""))?;

    Ok(())
  }

  #[cfg(target_os = "macos")]
  fn register_platform(&self, _scheme: &str) -> Result<()> {
    Err(Error::UnsupportedPlatform(
      "runtime deep link scheme registration is only supported on Windows; configure URL schemes in Info.plist on macOS",
    ))
  }

  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  fn register_platform(&self, _scheme: &str) -> Result<()> {
    Err(Error::UnsupportedPlatform(
      "runtime deep link scheme registration is only supported on Windows",
    ))
  }

  #[cfg(target_os = "windows")]
  fn is_registered_platform(&self, scheme: &str) -> Result<bool> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let exe_path = crate::process::current_binary(&self.app_handle.env())?;
    let expected_exe = dunce::simplified(&exe_path).to_string_lossy();

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let cmd_path = format!("Software\\Classes\\{scheme}\\shell\\open\\command");
    let Ok(cmd_key) = hkcu.open_subkey(&cmd_path) else {
      return Ok(false);
    };

    let Ok(command_value) = cmd_key.get_value::<String, _>("") else {
      return Ok(false);
    };

    Ok(
      extract_command_exe(&command_value)
        .is_some_and(|registered| registered.eq_ignore_ascii_case(expected_exe.as_ref())),
    )
  }

  #[cfg(target_os = "macos")]
  fn is_registered_platform(&self, scheme: &str) -> Result<bool> {
    let exe_path = crate::process::current_binary(&self.app_handle.env())?;
    let Some(info_plist_path) = macos_info_plist_path(&exe_path) else {
      return Ok(false);
    };

    if !info_plist_path.exists() {
      return Ok(false);
    }

    let dict: plist::Dictionary = plist::from_file(info_plist_path)?;
    Ok(plist_has_url_scheme(&dict, scheme))
  }

  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  fn is_registered_platform(&self, _scheme: &str) -> Result<bool> {
    Err(Error::UnsupportedPlatform(
      "deep link registration check is only supported on Windows and macOS",
    ))
  }
}

#[cfg(any(target_os = "windows", test))]
fn extract_command_exe(command: &str) -> Option<&str> {
  let trimmed = command.trim();
  if let Some(rest) = trimmed.strip_prefix('"') {
    let end = rest.find('"')?;
    Some(&rest[..end])
  } else {
    trimmed.split_whitespace().next()
  }
}

#[cfg(any(target_os = "macos", test))]
fn macos_info_plist_path(exe_path: &std::path::Path) -> Option<std::path::PathBuf> {
  let macos_dir = exe_path.parent()?;
  if macos_dir.file_name()?.to_str()? != "MacOS" {
    return None;
  }
  let contents_dir = macos_dir.parent()?;
  if contents_dir.file_name()?.to_str()? != "Contents" {
    return None;
  }
  Some(contents_dir.join("Info.plist"))
}

#[cfg(target_os = "macos")]
fn plist_has_url_scheme(dict: &plist::Dictionary, scheme: &str) -> bool {
  let Some(url_types) = dict.get("CFBundleURLTypes").and_then(|v| v.as_array()) else {
    return false;
  };

  url_types.iter().any(|entry| {
    entry
      .as_dictionary()
      .and_then(|d| d.get("CFBundleURLSchemes"))
      .and_then(|v| v.as_array())
      .is_some_and(|schemes| {
        schemes.iter().any(|s| {
          s.as_string()
            .is_some_and(|val| val.eq_ignore_ascii_case(scheme))
        })
      })
  })
}

/// Extension trait adding [`DeepLinkExt::deep_link`] to Tauri managers.
pub trait DeepLinkExt<R: Runtime> {
  /// Returns the deep link manager for this application.
  fn deep_link(&self) -> &DeepLink<R>;
}

impl<R: Runtime, T: Manager<R>> DeepLinkExt<R> for T {
  fn deep_link(&self) -> &DeepLink<R> {
    self.state::<DeepLink<R>>().inner()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::atomic::{AtomicUsize, Ordering};

  #[test]
  fn scheme_validation_accepts_valid_and_normalizes() {
    assert_eq!(validate_scheme("myapp").unwrap(), "myapp");
    assert_eq!(validate_scheme("  My-App.v2+dev ").unwrap(), "my-app.v2+dev");
    assert_eq!(validate_scheme("bricks").unwrap(), "bricks");
  }

  #[test]
  fn scheme_validation_rejects_invalid() {
    assert!(validate_scheme("").is_err());
    assert!(validate_scheme("   ").is_err());
    assert!(validate_scheme("1app").is_err());
    assert!(validate_scheme("-app").is_err());
    assert!(validate_scheme("my://app").is_err());
    assert!(validate_scheme("my_app").is_err());
    assert!(validate_scheme("my app").is_err());
  }

  #[test]
  fn url_state_and_listeners_track_opened_urls() {
    let state = DeepLinkState::default();
    assert!(state.get_current().is_none());

    let seen_count = Arc::new(AtomicUsize::new(0));
    let seen_clone = Arc::clone(&seen_count);
    state.add_listener(move |event| {
      seen_clone.fetch_add(event.urls().len(), Ordering::SeqCst);
    });

    // Empty updates should not overwrite or trigger.
    state.set_current(Vec::new());
    assert!(state.get_current().is_none());

    let urls = vec![
      Url::parse("bricks://open/session/42").unwrap(),
      Url::parse("bricks://settings").unwrap(),
    ];
    state.set_current(urls.clone());
    state.notify_listeners(&urls);

    assert_eq!(state.get_current(), Some(urls));
    assert_eq!(seen_count.load(Ordering::SeqCst), 2);
  }

  #[test]
  fn extract_urls_filters_by_configured_schemes() {
    let args = vec![
      OsString::from("--flag"),
      OsString::from("https://example.com"),
      OsString::from("bricks://chat/123"),
      OsString::from("not a url"),
    ];
    let schemes = vec!["bricks".to_string()];
    let extracted = extract_urls_from_args(&args, &schemes);
    assert_eq!(
      extracted,
      vec![Url::parse("bricks://chat/123").unwrap()]
    );
  }

  #[test]
  fn command_exe_extraction_handles_quoted_and_unquoted() {
    assert_eq!(
      extract_command_exe(r#""C:\Program Files\Bricks\bricks.exe" "%1""#),
      Some(r"C:\Program Files\Bricks\bricks.exe")
    );
    assert_eq!(
      extract_command_exe(r"C:\Bricks\bricks.exe %1"),
      Some(r"C:\Bricks\bricks.exe")
    );
  }

  #[test]
  fn macos_info_plist_resolution() {
    let exe = std::path::Path::new("/Applications/Bricks.app/Contents/MacOS/bricks");
    assert_eq!(
      macos_info_plist_path(exe),
      Some(std::path::PathBuf::from(
        "/Applications/Bricks.app/Contents/Info.plist"
      ))
    );
    assert_eq!(
      macos_info_plist_path(std::path::Path::new("/usr/local/bin/bricks")),
      None
    );
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn plist_scheme_detection() {
    let mut inner = plist::Dictionary::new();
    inner.insert(
      "CFBundleURLSchemes".to_string(),
      plist::Value::Array(vec![plist::Value::String("bricks".to_string())]),
    );
    let mut root = plist::Dictionary::new();
    root.insert(
      "CFBundleURLTypes".to_string(),
      plist::Value::Array(vec![plist::Value::Dictionary(inner)]),
    );

    assert!(plist_has_url_scheme(&root, "bricks"));
    assert!(plist_has_url_scheme(&root, "BRICKS"));
    assert!(!plist_has_url_scheme(&root, "other"));
  }
}
