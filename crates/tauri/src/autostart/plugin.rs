// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use crate::{
  AppHandle, Manager, Runtime, command,
  plugin::{Builder as PluginBuilder, TauriPlugin},
};

use super::{AutoLaunchManager, AutostartExt, Builder, Result};

#[command(root = "crate")]
fn enable<R: Runtime>(app: AppHandle<R>) -> Result<()> {
  app.autostart().enable()
}

#[command(root = "crate")]
fn disable<R: Runtime>(app: AppHandle<R>) -> Result<()> {
  app.autostart().disable()
}

#[command(root = "crate")]
fn is_enabled<R: Runtime>(app: AppHandle<R>) -> Result<bool> {
  app.autostart().is_enabled()
}

pub(crate) fn build_plugin<R: Runtime>(builder: Builder) -> TauriPlugin<R> {
  PluginBuilder::new("autostart")
    .invoke_handler(crate::generate_handler![
      #![plugin(autostart)]
      enable,
      disable,
      is_enabled,
    ])
    .setup(move |app, _api| {
      let config = builder.into_config(app)?;
      app.manage(AutoLaunchManager::<R>::new(config));
      Ok(())
    })
    .build()
}

/// Initializes the built-in `autostart` plugin with default settings.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new().build()
}
