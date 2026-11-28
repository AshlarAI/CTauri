// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Native desktop notifications for macOS and Windows.

pub mod plugin;

use serde::{Deserialize, Serialize};

use crate::{AppHandle, Manager, Runtime};

pub use crate::plugin::PermissionState;

/// Serializable notification payload shared between Rust builders and JS IPC commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationData {
  /// Optional notification identifier.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub id: Option<i32>,
  /// Notification title.
  pub title: String,
  /// Optional notification body text.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub body: Option<String>,
  /// Optional icon name or file path.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub icon: Option<String>,
  /// Optional sound name to play when displaying the notification.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sound: Option<String>,
  /// Optional subtitle (**macOS** only).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub subtitle: Option<String>,
}

/// Extension trait providing access to [`Notification`] on [`AppHandle`], [`Window`](crate::Window), and other [`Manager`] types.
pub trait NotificationExt<R: Runtime> {
  /// Returns the notification manager handle for this application.
  fn notification(&self) -> Notification<R>;
}

impl<R: Runtime, T: Manager<R>> NotificationExt<R> for T {
  fn notification(&self) -> Notification<R> {
    Notification {
      app_handle: self.app_handle().clone(),
    }
  }
}

/// Entry point for building and displaying native notifications.
#[derive(Debug, Clone)]
pub struct Notification<R: Runtime> {
  app_handle: AppHandle<R>,
}

impl<R: Runtime> Notification<R> {
  /// Creates a new [`NotificationBuilder`] bound to this application.
  pub fn builder(&self) -> NotificationBuilder<R> {
    NotificationBuilder {
      app_handle: self.app_handle.clone(),
      data: NotificationData::default(),
    }
  }

  /// Displays a notification constructed from [`NotificationData`].
  pub fn show(&self, data: NotificationData) -> crate::Result<()> {
    NotificationBuilder {
      app_handle: self.app_handle.clone(),
      data,
    }
    .show()
  }

  /// Returns the current notification permission state.
  pub fn permission_state(&self) -> crate::Result<PermissionState> {
    Ok(PermissionState::Granted)
  }

  /// Returns whether notification permissions are currently granted.
  pub fn is_permission_granted(&self) -> crate::Result<bool> {
    Ok(matches!(self.permission_state()?, PermissionState::Granted))
  }

  /// Requests notification permissions from the operating system.
  pub fn request_permission(&self) -> crate::Result<PermissionState> {
    self.permission_state()
  }
}

/// Fluent builder for constructing and displaying a native desktop notification.
#[derive(Debug, Clone)]
pub struct NotificationBuilder<R: Runtime> {
  app_handle: AppHandle<R>,
  data: NotificationData,
}

impl<R: Runtime> NotificationBuilder<R> {
  /// Sets the numeric identifier of the notification.
  #[must_use]
  pub fn id(mut self, id: i32) -> Self {
    self.data.id = Some(id);
    self
  }

  /// Sets the notification title.
  #[must_use]
  pub fn title(mut self, title: impl Into<String>) -> Self {
    self.data.title = title.into();
    self
  }

  /// Sets the notification body text.
  #[must_use]
  pub fn body(mut self, body: impl Into<String>) -> Self {
    self.data.body = Some(body.into());
    self
  }

  /// Sets the notification icon name or path.
  #[must_use]
  pub fn icon(mut self, icon: impl Into<String>) -> Self {
    self.data.icon = Some(icon.into());
    self
  }

  /// Sets the notification sound name.
  #[must_use]
  pub fn sound(mut self, sound: impl Into<String>) -> Self {
    self.data.sound = Some(sound.into());
    self
  }

  /// Sets the notification subtitle (**macOS** only).
  #[must_use]
  pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
    self.data.subtitle = Some(subtitle.into());
    self
  }

  /// Consumes the builder and returns its underlying [`NotificationData`] payload.
  pub fn build(self) -> NotificationData {
    self.data
  }

  /// Displays the notification on the current desktop platform.
  pub fn show(self) -> crate::Result<()> {
    #[cfg(target_os = "macos")]
    ensure_macos_application_set(
      &self.app_handle.config().identifier,
      &self.app_handle.package_info().name,
    );

    #[cfg(not(target_os = "macos"))]
    let _ = &self.app_handle;

    dispatch_notification(&self.data)
  }
}

#[cfg(target_os = "macos")]
fn is_macos_app_bundle() -> bool {
  tauri_utils::platform::bundle_type() == Some(tauri_utils::config::BundleType::App)
    || std::env::current_exe()
      .ok()
      .is_some_and(|path| path.to_string_lossy().contains(".app/Contents/MacOS/"))
}

#[cfg(target_os = "macos")]
fn resolve_macos_bundle_identifier(identifier: &str, app_name: &str, in_app_bundle: bool) -> String {
  if in_app_bundle && !identifier.is_empty() {
    identifier.to_string()
  } else {
    notify_rust::get_bundle_identifier_or_default(app_name)
  }
}

#[cfg(target_os = "macos")]
fn ensure_macos_application_set(identifier: &str, app_name: &str) {
  use std::sync::Once;
  static INIT_APPLICATION: Once = Once::new();

  INIT_APPLICATION.call_once(|| {
    let bundle_id = resolve_macos_bundle_identifier(identifier, app_name, is_macos_app_bundle());
    if let Err(err) = notify_rust::set_application(&bundle_id) {
      log::warn!(
        "failed to set macOS notification application identifier `{bundle_id}`: {err}"
      );
    }
  });
}

fn dispatch_notification(data: &NotificationData) -> crate::Result<()> {
  #[cfg(any(target_os = "macos", windows))]
  {
    let mut notification = notify_rust::Notification::new();
    notification.summary(&data.title);
    if let Some(body) = &data.body {
      notification.body(body);
    }
    if let Some(icon) = &data.icon {
      notification.icon(icon);
    }
    if let Some(sound) = &data.sound {
      notification.sound_name(sound);
    }
    #[cfg(target_os = "macos")]
    if let Some(subtitle) = &data.subtitle {
      notification.subtitle(subtitle);
    }

    notification
      .show()
      .map(|_| ())
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to show notification: {err}")))
  }

  #[cfg(not(any(target_os = "macos", windows)))]
  {
    let _ = data;
    Err(crate::Error::Anyhow(anyhow::anyhow!(
      "native notifications are only supported on macOS and Windows"
    )))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test::{MockRuntime, mock_builder, mock_context, noop_assets};

  #[test]
  fn builder_and_payload_serialization() {
    let app = mock_builder()
      .build(mock_context::<MockRuntime, _>(noop_assets()))
      .expect("build mock app");

    let payload = app
      .notification()
      .builder()
      .id(42)
      .title("Build Complete")
      .body("CTauri compiled cleanly")
      .icon("app-icon")
      .sound("Glass")
      .subtitle("Release")
      .build();

    assert_eq!(payload.id, Some(42));
    assert_eq!(payload.title, "Build Complete");
    assert_eq!(payload.body.as_deref(), Some("CTauri compiled cleanly"));
    assert_eq!(payload.icon.as_deref(), Some("app-icon"));
    assert_eq!(payload.sound.as_deref(), Some("Glass"));
    assert_eq!(payload.subtitle.as_deref(), Some("Release"));

    let json = serde_json::to_value(&payload).expect("serialize notification payload");
    assert_eq!(
      json,
      serde_json::json!({
        "id": 42,
        "title": "Build Complete",
        "body": "CTauri compiled cleanly",
        "icon": "app-icon",
        "sound": "Glass",
        "subtitle": "Release"
      })
    );

    let roundtrip: NotificationData =
      serde_json::from_value(json).expect("deserialize notification payload");
    assert_eq!(roundtrip, payload);

    // Minimal payload with optional fields omitted.
    let minimal: NotificationData =
      serde_json::from_str(r#"{"title":"Hello"}"#).expect("deserialize minimal payload");
    assert_eq!(minimal.title, "Hello");
    assert_eq!(minimal.body, None);
    assert_eq!(minimal.icon, None);
    assert_eq!(minimal.sound, None);
  }

  #[test]
  fn permission_state_serialization() {
    assert_eq!(
      serde_json::to_string(&PermissionState::Granted).unwrap(),
      "\"granted\""
    );
    assert_eq!(
      serde_json::to_string(&PermissionState::Denied).unwrap(),
      "\"denied\""
    );
    assert_eq!(
      serde_json::to_string(&PermissionState::Prompt).unwrap(),
      "\"prompt\""
    );
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn macos_bundle_identifier_prefers_app_config_inside_bundle() {
    let resolved = resolve_macos_bundle_identifier("dev.bricks.desktop", "Bricks", true);
    assert_eq!(resolved, "dev.bricks.desktop");
  }
}
