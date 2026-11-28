// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use crate::{
  AppHandle, Manager, RunEvent, Runtime, command,
  plugin::{Builder, TauriPlugin},
};

use super::{KeepAwake, KeepAwakeExt};

#[command(root = "crate")]
fn set<R: Runtime>(app: AppHandle<R>, active: bool) -> crate::Result<()> {
  app.keep_awake().set(active)
}

#[command(root = "crate")]
fn active<R: Runtime>(app: AppHandle<R>) -> bool {
  app.keep_awake().active()
}

pub(crate) fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("keep-awake")
    .invoke_handler(crate::generate_handler![
      #![plugin(keep_awake)]
      set,
      active,
    ])
    .setup(|app, _api| {
      app.manage(KeepAwake::new());
      Ok(())
    })
    .on_event(|app, event| {
      if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit)
        && let Some(keep_awake) = app.try_state::<KeepAwake>()
      {
        let _ = keep_awake.set(false);
      }
    })
    .build()
}
