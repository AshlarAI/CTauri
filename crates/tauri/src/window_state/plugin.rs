// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Plugin builder and IPC commands for `window-state`.

use std::{collections::HashSet, sync::Arc};

use crate::{
  AppHandle, Manager, RunEvent, Runtime, Window, WindowEvent, command,
  plugin::{Builder as PluginBuilder, TauriPlugin},
};

use super::{
  AppHandleExt, DEFAULT_STATE_FILENAME, StateFlags, WindowExt, WindowState, WindowStateCache,
  capture_window_state, read_states_from_path, state_file_path, write_states_to_path,
};

/// Builder for configuring the native `window-state` plugin.
pub struct Builder {
  filename: String,
  state_flags: StateFlags,
  denylist: HashSet<String>,
}

impl Default for Builder {
  fn default() -> Self {
    Self {
      filename: DEFAULT_STATE_FILENAME.to_string(),
      state_flags: StateFlags::DEFAULT,
      denylist: HashSet::new(),
    }
  }
}

impl Builder {
  /// Creates a new `window-state` plugin builder with [`StateFlags::DEFAULT`].
  pub fn new() -> Self {
    Self::default()
  }

  /// Sets the filename used inside the app config directory (defaults to `.window-state.json`).
  #[must_use]
  pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
    self.filename = filename.into();
    self
  }

  /// Sets the [`StateFlags`] used when saving and restoring windows automatically.
  #[must_use]
  pub fn with_state_flags(mut self, flags: StateFlags) -> Self {
    self.state_flags = flags;
    self
  }

  /// Excludes the listed window labels from automatic state saving and restoring.
  #[must_use]
  pub fn with_denylist<I, S>(mut self, denylist: I) -> Self
  where
    I: IntoIterator<Item = S>,
    S: Into<String>,
  {
    self.denylist = denylist.into_iter().map(Into::into).collect();
    self
  }

  /// Builds the `window-state` [`TauriPlugin`].
  pub fn build<R: Runtime>(self) -> TauriPlugin<R> {
    let filename = self.filename;
    let flags = self.state_flags;
    let denylist = self.denylist;

    PluginBuilder::new("window-state")
      .invoke_handler(crate::generate_handler![
        #![plugin(window_state)]
        save_window_state,
        restore_state,
        restore_state_current,
      ])
      .setup(move |app, _api| {
        let cache = Arc::new(WindowStateCache::new(filename, flags, denylist));
        if let Ok(path) = state_file_path(app, &cache.filename) {
          let loaded = read_states_from_path(&path);
          *cache.states.lock().unwrap() = loaded;
        }
        app.manage(cache);
        Ok(())
      })
      .on_window_ready(move |window| {
        let app = window.app_handle().clone();
        let Some(cache) = app.try_state::<Arc<WindowStateCache>>() else {
          return;
        };
        let label = window.label().to_string();
        if cache.is_denied(&label) {
          return;
        }

        // Respect `visible: false` at boot: never call `show()` during automatic boot restore
        // when the window config or initial window state is hidden.
        let mut restore_flags = cache.flags;
        let is_config_hidden = app
          .config()
          .app
          .windows
          .iter()
          .find(|w| w.label == label)
          .is_some_and(|w| !w.visible);
        if is_config_hidden || !window.is_visible().unwrap_or(true) {
          restore_flags.remove(StateFlags::VISIBLE);
        }

        if let Err(err) = window.restore_state(restore_flags) {
          log::warn!("failed to restore state for window `{label}`: {err}");
        }

        let window_for_events = window.clone();
        let cache_for_events = Arc::clone(&cache);
        window.on_window_event(move |event| match event {
          WindowEvent::Moved(pos) => {
            update_cached_position(&window_for_events, &cache_for_events, pos.x, pos.y);
          }
          WindowEvent::Resized(size) => {
            update_cached_size(
              &window_for_events,
              &cache_for_events,
              size.width,
              size.height,
            );
          }
          WindowEvent::CloseRequested { .. } => {
            let _ = window_for_events.save_window_state(cache_for_events.flags);
          }
          WindowEvent::Destroyed => {
            flush_cache(&window_for_events.app_handle(), &cache_for_events);
          }
          _ => {}
        });
      })
      .on_event(|app, event| {
        if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit)
          && let Some(cache) = app.try_state::<Arc<WindowStateCache>>()
        {
          let _ = app.save_window_state(cache.flags);
        }
      })
      .build()
  }
}

/// Initializes the `window-state` plugin with default settings.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new().build()
}

fn update_cached_position<R: Runtime>(
  window: &Window<R>,
  cache: &WindowStateCache,
  x: i32,
  y: i32,
) {
  if !cache.flags.contains(StateFlags::POSITION)
    || window.is_minimized().unwrap_or(false)
    || window.is_maximized().unwrap_or(false)
    || window.is_fullscreen().unwrap_or(false)
  {
    return;
  }

  let label = window.label();
  let mut guard = cache.states.lock().unwrap();
  let entry = guard.entry(label.to_string()).or_default();
  entry.x = x;
  entry.y = y;
  entry.prev_x = Some(x);
  entry.prev_y = Some(y);
  if let Ok(scale) = window.scale_factor()
    && scale > 0.0
  {
    entry.scale_factor = Some(scale);
  }
}

fn update_cached_size<R: Runtime>(
  window: &Window<R>,
  cache: &WindowStateCache,
  width: u32,
  height: u32,
) {
  if window.is_minimized().unwrap_or(false) {
    return;
  }

  let maximized = window.is_maximized().unwrap_or(false);
  let fullscreen = window.is_fullscreen().unwrap_or(false);
  let label = window.label();
  let mut guard = cache.states.lock().unwrap();
  let entry: &mut WindowState = guard.entry(label.to_string()).or_default();

  if cache.flags.contains(StateFlags::MAXIMIZED) {
    entry.maximized = maximized;
  }
  if cache.flags.contains(StateFlags::FULLSCREEN) {
    entry.fullscreen = fullscreen;
  }
  if cache.flags.contains(StateFlags::SIZE)
    && !maximized
    && !fullscreen
    && width > 0
    && height > 0
  {
    entry.width = width;
    entry.height = height;
    entry.prev_width = Some(width);
    entry.prev_height = Some(height);
  }
  if let Ok(prev) = capture_window_state(window, Some(entry), StateFlags::DECORATIONS) {
    entry.decorated = prev.decorated;
  }
}

fn flush_cache<R: Runtime>(app: &AppHandle<R>, cache: &WindowStateCache) {
  if let Ok(path) = state_file_path(app, &cache.filename) {
    let snapshot = cache.states.lock().unwrap().clone();
    if let Err(err) = write_states_to_path(&path, &snapshot) {
      log::warn!(
        "failed to persist window state to `{}`: {err}",
        path.display()
      );
    }
  }
}

#[command(root = "crate")]
async fn save_window_state<R: Runtime>(
  app: AppHandle<R>,
  flags: Option<StateFlags>,
) -> crate::Result<()> {
  app.save_window_state(flags.unwrap_or(StateFlags::DEFAULT))
}

#[command(root = "crate")]
async fn restore_state<R: Runtime>(
  app: AppHandle<R>,
  label: String,
  flags: Option<StateFlags>,
) -> crate::Result<()> {
  app.restore_state(&label, flags.unwrap_or(StateFlags::DEFAULT))
}

#[command(root = "crate")]
async fn restore_state_current<R: Runtime>(
  window: Window<R>,
  flags: Option<StateFlags>,
) -> crate::Result<()> {
  window.restore_state(flags.unwrap_or(StateFlags::DEFAULT))
}
