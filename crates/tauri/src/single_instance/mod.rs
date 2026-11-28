// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Native single-instance support unified with Chromium's `ProcessSingleton`.
//!
//! Under `tauri-runtime-cef`, Chromium enforces the single-instance lock on the
//! root cache path and forwards secondary launches to the primary instance via
//! `on_already_running_app_relaunch`, which CTauri surfaces as
//! [`crate::RunEvent::Relaunch`]. This module listens to that event without
//! creating a competing lock file or socket, avoiding any lock conflict with CEF.

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::{AppHandle, Emitter, Manager, RunEvent, Runtime, plugin::TauriPlugin};

pub(crate) mod plugin;

/// Event name emitted when a secondary instance hands off its launch arguments.
pub const RELAUNCH_EVENT: &str = "single-instance://relaunch";

/// Payload delivered when a secondary instance relaunches the application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaunchPayload {
  /// Command-line arguments passed to the secondary instance.
  pub args: Vec<String>,
  /// Working directory of the secondary instance.
  pub cwd: String,
}

type RelaunchCallback<R> = Box<dyn Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static>;

pub(crate) struct SingleInstanceState<R: Runtime> {
  callbacks: Mutex<Vec<Arc<RelaunchCallback<R>>>>,
}

impl<R: Runtime> Default for SingleInstanceState<R> {
  fn default() -> Self {
    Self {
      callbacks: Mutex::new(Vec::new()),
    }
  }
}

impl<R: Runtime> SingleInstanceState<R> {
  fn register<F>(&self, callback: F)
  where
    F: Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
  {
    if let Ok(mut guard) = self.callbacks.lock() {
      guard.push(Arc::new(Box::new(callback)));
    }
  }

  pub(crate) fn dispatch(&self, app: &AppHandle<R>, args: Vec<String>, cwd: String) {
    let callbacks: Vec<Arc<RelaunchCallback<R>>> = self
      .callbacks
      .lock()
      .map(|guard| guard.clone())
      .unwrap_or_default();

    for cb in callbacks {
      cb(app, args.clone(), cwd.clone());
    }

    let _ = app.emit(RELAUNCH_EVENT, RelaunchPayload { args, cwd });
  }
}

/// Accessor for single-instance relaunch handling.
pub struct SingleInstance<'a, R: Runtime> {
  app: &'a AppHandle<R>,
}

impl<'a, R: Runtime> SingleInstance<'a, R> {
  /// Registers a callback invoked whenever a secondary instance relaunches the app.
  pub fn on_relaunch<F>(&self, callback: F)
  where
    F: Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
  {
    if let Some(state) = self.app.try_state::<SingleInstanceState<R>>() {
      state.register(callback);
    }
  }

  /// Dispatches a relaunch notification to registered listeners and frontend subscribers.
  pub fn notify_relaunch(&self, args: Vec<String>, cwd: String) {
    if let Some(state) = self.app.try_state::<SingleInstanceState<R>>() {
      state.dispatch(self.app, args, cwd);
    }
  }
}

/// Extension trait adding [`SingleInstanceExt::single_instance`] to Tauri managers.
pub trait SingleInstanceExt<R: Runtime> {
  /// Returns the single-instance handle for registering relaunch callbacks.
  fn single_instance(&self) -> SingleInstance<'_, R>;
}

impl<R: Runtime, T: Manager<R>> SingleInstanceExt<R> for T {
  fn single_instance(&self) -> SingleInstance<'_, R> {
    SingleInstance {
      app: self.app_handle(),
    }
  }
}

/// Creates a plugin that invokes `callback` whenever a secondary instance relaunches the app.
///
/// This integrates cleanly with CEF's `ProcessSingleton` (`RunEvent::Relaunch`) without
/// opening a competing OS lock.
pub fn init<R, F>(callback: F) -> TauriPlugin<R>
where
  R: Runtime,
  F: Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
{
  let cb = Arc::new(callback);
  crate::plugin::Builder::new("single-instance-listener")
    .on_event(move |app, event| {
      if let RunEvent::Relaunch { args, cwd } = event {
        cb(app, args.clone(), cwd.clone());
      }
    })
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn relaunch_payload_round_trip() {
    let payload = RelaunchPayload {
      args: vec!["bricks".into(), "bricks://open/123".into()],
      cwd: "/Users/test/project".into(),
    };
    let json = serde_json::to_string(&payload).expect("serialize");
    let decoded: RelaunchPayload = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, payload);
  }
}
