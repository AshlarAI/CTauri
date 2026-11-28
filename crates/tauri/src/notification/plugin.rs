// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Plugin builder and IPC commands for `notification`.

use crate::{
  AppHandle, Runtime, command,
  plugin::{Builder, TauriPlugin},
};

use super::{NotificationData, NotificationExt, PermissionState};

/// Initializes the `notification` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("notification")
    .invoke_handler(crate::generate_handler![
      #![plugin(notification)]
      notify,
      is_permission_granted,
      request_permission,
    ])
    .build()
}

#[command(root = "crate")]
async fn notify<R: Runtime>(app: AppHandle<R>, options: NotificationData) -> crate::Result<()> {
  app.notification().show(options)
}

#[command(root = "crate")]
async fn is_permission_granted<R: Runtime>(app: AppHandle<R>) -> crate::Result<bool> {
  app.notification().is_permission_granted()
}

#[command(root = "crate")]
async fn request_permission<R: Runtime>(app: AppHandle<R>) -> crate::Result<PermissionState> {
  app.notification().request_permission()
}
