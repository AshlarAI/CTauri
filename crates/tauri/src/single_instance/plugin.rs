// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use crate::{
  Manager, RunEvent, Runtime,
  plugin::{Builder, TauriPlugin},
};

use super::SingleInstanceState;

pub(crate) fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("single-instance")
    .setup(|app, _api| {
      app.manage(SingleInstanceState::<R>::default());
      Ok(())
    })
    .on_event(|app, event| {
      if let RunEvent::Relaunch { args, cwd } = event
        && let Some(state) = app.try_state::<SingleInstanceState<R>>()
      {
        state.dispatch(app, args.clone(), cwd.clone());
      }
    })
    .build()
}
