// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use global_hotkey::GlobalHotKeyEvent;

use crate::{
  AppHandle, Manager, RunEvent, Runtime, command,
  plugin::{Builder, TauriPlugin},
};

use super::{GlobalShortcut, GlobalShortcutExt, Result};

#[command(root = "crate")]
fn register<R: Runtime>(app: AppHandle<R>, shortcut: String) -> Result<u32> {
  app.global_shortcut().register_with_id(shortcut)
}

#[command(root = "crate")]
fn unregister<R: Runtime>(app: AppHandle<R>, shortcut: String) -> Result<()> {
  app.global_shortcut().unregister(shortcut)
}

#[command(root = "crate")]
fn unregister_all<R: Runtime>(app: AppHandle<R>) -> Result<()> {
  app.global_shortcut().unregister_all()
}

#[command(root = "crate")]
fn is_registered<R: Runtime>(app: AppHandle<R>, shortcut: String) -> Result<bool> {
  app.global_shortcut().is_registered(shortcut)
}

/// Initializes the built-in `global-shortcut` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("global-shortcut")
    .invoke_handler(crate::generate_handler![
      #![plugin(global_shortcut)]
      register,
      unregister,
      unregister_all,
      is_registered,
    ])
    .setup(|app, _api| {
      app.manage(GlobalShortcut::new(app.clone()));

      let app_handle = app.clone();
      GlobalHotKeyEvent::set_event_handler(Some(move |event| {
        app_handle.global_shortcut().handle_event(event);
      }));

      Ok(())
    })
    .on_event(|app, event| {
      if matches!(event, RunEvent::Exit)
        && let Some(shortcuts) = app.try_state::<GlobalShortcut<R>>()
      {
        let _ = shortcuts.unregister_all();
      }
    })
    .build()
}
