// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Save and restore window geometry, state, and monitor placement across application launches.

pub mod plugin;

use std::{
  collections::{HashMap, HashSet},
  fs,
  path::{Path, PathBuf},
  sync::{Arc, Mutex},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
  AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow, Window,
  sealed::ManagerBase,
};

/// Default filename used to persist window state in the app config directory.
pub const DEFAULT_STATE_FILENAME: &str = ".window-state.json";

bitflags::bitflags! {
  /// Flags controlling which window properties are saved and restored.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
  pub struct StateFlags: u32 {
    /// Save and restore the window inner size.
    const SIZE = 1 << 0;
    /// Save and restore the window outer position.
    const POSITION = 1 << 1;
    /// Save and restore the maximized state.
    const MAXIMIZED = 1 << 2;
    /// Save and restore the visibility state.
    const VISIBLE = 1 << 3;
    /// Save and restore the window decorations state.
    const DECORATIONS = 1 << 4;
    /// Save and restore the fullscreen state.
    const FULLSCREEN = 1 << 5;
    /// Save and restore all supported window state flags.
    const ALL = Self::SIZE.bits()
      | Self::POSITION.bits()
      | Self::MAXIMIZED.bits()
      | Self::VISIBLE.bits()
      | Self::DECORATIONS.bits()
      | Self::FULLSCREEN.bits();
  }
}

impl StateFlags {
  /// Default flags used when restoring windows automatically at boot.
  ///
  /// Intentionally omits [`StateFlags::VISIBLE`] so windows configured with
  /// `visible: false` remain hidden until the application explicitly shows them.
  pub const DEFAULT: Self = Self::from_bits_truncate(
    Self::SIZE.bits()
      | Self::POSITION.bits()
      | Self::MAXIMIZED.bits()
      | Self::DECORATIONS.bits()
      | Self::FULLSCREEN.bits(),
  );
}

impl Default for StateFlags {
  fn default() -> Self {
    Self::DEFAULT
  }
}

impl Serialize for StateFlags {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(self.bits())
  }
}

impl<'de> Deserialize<'de> for StateFlags {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let bits = u32::deserialize(deserializer)?;
    Ok(Self::from_bits_truncate(bits))
  }
}

/// Persisted geometry and state for a single window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
  /// Whether the window is maximized.
  pub maximized: bool,
  /// Whether the window is fullscreen.
  pub fullscreen: bool,
  /// Whether the window has native decorations.
  pub decorated: bool,
  /// Whether the window was visible when saved.
  pub visible: bool,
  /// Restored inner width in physical pixels.
  pub width: u32,
  /// Restored inner height in physical pixels.
  pub height: u32,
  /// Restored outer x coordinate in physical pixels.
  pub x: i32,
  /// Restored outer y coordinate in physical pixels.
  pub y: i32,
  /// Previous unmaximized x coordinate in physical pixels.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub prev_x: Option<i32>,
  /// Previous unmaximized y coordinate in physical pixels.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub prev_y: Option<i32>,
  /// Previous unmaximized width in physical pixels.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub prev_width: Option<u32>,
  /// Previous unmaximized height in physical pixels.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub prev_height: Option<u32>,
  /// Display scale factor recorded when this state was captured.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub scale_factor: Option<f64>,
}

impl Default for WindowState {
  fn default() -> Self {
    Self {
      maximized: false,
      fullscreen: false,
      decorated: true,
      visible: true,
      width: 0,
      height: 0,
      x: 0,
      y: 0,
      prev_x: None,
      prev_y: None,
      prev_width: None,
      prev_height: None,
      scale_factor: None,
    }
  }
}

/// Physical monitor work-area bounds used to keep restored windows on-screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorBounds {
  /// Top-left x coordinate in physical pixels.
  pub x: i32,
  /// Top-left y coordinate in physical pixels.
  pub y: i32,
  /// Width in physical pixels.
  pub width: u32,
  /// Height in physical pixels.
  pub height: u32,
  /// Scale factor of the monitor.
  pub scale_factor: f64,
}

impl From<&Monitor> for MonitorBounds {
  fn from(monitor: &Monitor) -> Self {
    let work_area = monitor.work_area();
    if work_area.size.width > 0 && work_area.size.height > 0 {
      Self {
        x: work_area.position.x,
        y: work_area.position.y,
        width: work_area.size.width,
        height: work_area.size.height,
        scale_factor: monitor.scale_factor(),
      }
    } else {
      let pos = monitor.position();
      let size = monitor.size();
      Self {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        scale_factor: monitor.scale_factor(),
      }
    }
  }
}

/// Planned actions computed for restoring a window's state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RestorePlan {
  pub size: Option<PhysicalSize<u32>>,
  pub position: Option<PhysicalPosition<i32>>,
  pub maximize: bool,
  pub fullscreen: bool,
  pub decorated: Option<bool>,
  /// `Some(true)` to show, `Some(false)` to hide, `None` to leave visibility untouched.
  pub visibility: Option<bool>,
}

/// Managed in-memory cache and configuration for persisted window states.
pub(crate) struct WindowStateCache {
  pub(crate) states: Mutex<HashMap<String, WindowState>>,
  pub(crate) filename: String,
  pub(crate) flags: StateFlags,
  pub(crate) denylist: HashSet<String>,
}

impl WindowStateCache {
  pub(crate) fn new(filename: String, flags: StateFlags, denylist: HashSet<String>) -> Self {
    Self {
      states: Mutex::new(HashMap::new()),
      filename,
      flags,
      denylist,
    }
  }

  pub(crate) fn is_denied(&self, label: &str) -> bool {
    self.denylist.contains(label)
  }
}

/// Extension methods on [`AppHandle`] for saving and restoring window state.
pub trait AppHandleExt<R: Runtime> {
  /// Saves the state of all open windows to disk using the provided [`StateFlags`].
  fn save_window_state(&self, flags: StateFlags) -> crate::Result<()>;

  /// Restores the saved state for the window identified by `label`.
  fn restore_state(&self, label: &str, flags: StateFlags) -> crate::Result<()>;

  /// Restores the saved state for all currently open windows.
  fn restore_state_current(&self, flags: StateFlags) -> crate::Result<()>;
}

/// Extension methods on [`Window`] and [`WebviewWindow`] for saving and restoring state.
pub trait WindowExt<R: Runtime> {
  /// Restores this window's saved state according to `flags`.
  fn restore_state(&self, flags: StateFlags) -> crate::Result<()>;

  /// Captures and persists this window's current state according to `flags`.
  fn save_window_state(&self, flags: StateFlags) -> crate::Result<()>;
}

impl<R: Runtime> AppHandleExt<R> for AppHandle<R> {
  fn save_window_state(&self, flags: StateFlags) -> crate::Result<()> {
    let windows = self.manager().windows();
    let mut snapshot = HashMap::new();

    if let Some(cache) = self.try_state::<Arc<WindowStateCache>>() {
      let mut guard = cache.states.lock().unwrap();
      for (label, window) in windows {
        if cache.is_denied(&label) {
          continue;
        }
        let prev = guard.get(&label).cloned();
        if let Ok(state) = capture_window_state(&window, prev.as_ref(), flags) {
          guard.insert(label, state);
        }
      }
      snapshot.clone_from(&guard);
      drop(guard);
      let path = state_file_path(self, &cache.filename)?;
      write_states_to_path(&path, &snapshot)
    } else {
      let path = state_file_path(self, DEFAULT_STATE_FILENAME)?;
      let mut existing = read_states_from_path(&path);
      for (label, window) in windows {
        let prev = existing.get(&label).cloned();
        if let Ok(state) = capture_window_state(&window, prev.as_ref(), flags) {
          existing.insert(label, state);
        }
      }
      write_states_to_path(&path, &existing)
    }
  }

  fn restore_state(&self, label: &str, flags: StateFlags) -> crate::Result<()> {
    let window = self
      .manager()
      .get_window(label)
      .ok_or(crate::Error::WindowNotFound)?;
    window.restore_state(flags)
  }

  fn restore_state_current(&self, flags: StateFlags) -> crate::Result<()> {
    for window in self.manager().windows().into_values() {
      window.restore_state(flags)?;
    }
    Ok(())
  }
}

impl<R: Runtime> WindowExt<R> for Window<R> {
  fn restore_state(&self, flags: StateFlags) -> crate::Result<()> {
    let app = self.app_handle();
    let label = self.label();

    let saved = if let Some(cache) = app.try_state::<Arc<WindowStateCache>>() {
      if cache.is_denied(label) {
        return Ok(());
      }
      cache.states.lock().unwrap().get(label).cloned()
    } else {
      let path = state_file_path(app, DEFAULT_STATE_FILENAME)?;
      read_states_from_path(&path).get(label).cloned()
    };

    let Some(saved) = saved else {
      return Ok(());
    };

    let config_visible = app
      .config()
      .app
      .windows
      .iter()
      .find(|w| w.label == label)
      .map(|w| w.visible);

    let monitors = collect_monitor_bounds(self);
    let plan = compute_restore_plan(&saved, flags, config_visible, &monitors);
    apply_restore_plan(self, &plan)
  }

  fn save_window_state(&self, flags: StateFlags) -> crate::Result<()> {
    let app = self.app_handle();
    let label = self.label().to_string();

    if let Some(cache) = app.try_state::<Arc<WindowStateCache>>() {
      if cache.is_denied(&label) {
        return Ok(());
      }
      let snapshot = {
        let mut guard = cache.states.lock().unwrap();
        let prev = guard.get(&label).cloned();
        if let Ok(state) = capture_window_state(self, prev.as_ref(), flags) {
          guard.insert(label, state);
        }
        guard.clone()
      };
      let path = state_file_path(app, &cache.filename)?;
      write_states_to_path(&path, &snapshot)
    } else {
      let path = state_file_path(app, DEFAULT_STATE_FILENAME)?;
      let mut existing = read_states_from_path(&path);
      let prev = existing.get(&label).cloned();
      if let Ok(state) = capture_window_state(self, prev.as_ref(), flags) {
        existing.insert(label, state);
      }
      write_states_to_path(&path, &existing)
    }
  }
}

impl<R: Runtime> WindowExt<R> for WebviewWindow<R> {
  fn restore_state(&self, flags: StateFlags) -> crate::Result<()> {
    self.as_ref().window().restore_state(flags)
  }

  fn save_window_state(&self, flags: StateFlags) -> crate::Result<()> {
    self.as_ref().window().save_window_state(flags)
  }
}

pub(crate) fn state_file_path<R: Runtime>(
  app: &AppHandle<R>,
  filename: &str,
) -> crate::Result<PathBuf> {
  Ok(app.path().app_config_dir()?.join(filename))
}

pub(crate) fn read_states_from_path(path: &Path) -> HashMap<String, WindowState> {
  match fs::read(path) {
    Ok(bytes) => match serde_json::from_slice(&bytes) {
      Ok(states) => states,
      Err(err) => {
        log::warn!(
          "failed to parse window state file `{}`: {err}",
          path.display()
        );
        HashMap::new()
      }
    },
    Err(err) if err.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
    Err(err) => {
      log::warn!(
        "failed to read window state file `{}`: {err}",
        path.display()
      );
      HashMap::new()
    }
  }
}

pub(crate) fn write_states_to_path(
  path: &Path,
  states: &HashMap<String, WindowState>,
) -> crate::Result<()> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent)?;
  }
  let json = serde_json::to_vec_pretty(states)?;
  fs::write(path, json)?;
  Ok(())
}

fn collect_monitor_bounds<R: Runtime>(window: &Window<R>) -> Vec<MonitorBounds> {
  let primary_pos = window
    .primary_monitor()
    .ok()
    .flatten()
    .map(|m| *m.position());

  let mut monitors: Vec<MonitorBounds> = window
    .available_monitors()
    .unwrap_or_default()
    .iter()
    .map(MonitorBounds::from)
    .collect();

  // Place the primary monitor first so fallback clamping always picks it first.
  if let Some(primary) = primary_pos
    && let Some(idx) = monitors
      .iter()
      .position(|m| m.x == primary.x || (m.x <= primary.x && primary.x < m.x + m.width as i32))
  {
    monitors.swap(0, idx);
  }

  monitors
}

pub(crate) fn capture_window_state<R: Runtime>(
  window: &Window<R>,
  previous: Option<&WindowState>,
  flags: StateFlags,
) -> crate::Result<WindowState> {
  let mut state = previous.cloned().unwrap_or_default();
  let is_minimized = window.is_minimized().unwrap_or(false);
  let is_maximized = window.is_maximized().unwrap_or(state.maximized);
  let is_fullscreen = window.is_fullscreen().unwrap_or(state.fullscreen);

  if flags.contains(StateFlags::MAXIMIZED) {
    state.maximized = is_maximized;
  }
  if flags.contains(StateFlags::FULLSCREEN) {
    state.fullscreen = is_fullscreen;
  }
  if flags.contains(StateFlags::DECORATIONS)
    && let Ok(decorated) = window.is_decorated()
  {
    state.decorated = decorated;
  }
  if flags.contains(StateFlags::VISIBLE)
    && let Ok(visible) = window.is_visible()
  {
    state.visible = visible;
  }

  if !is_minimized && !is_maximized && !is_fullscreen {
    if flags.contains(StateFlags::SIZE)
      && let Ok(size) = window.inner_size()
      && size.width > 0
      && size.height > 0
    {
      state.width = size.width;
      state.height = size.height;
      state.prev_width = Some(size.width);
      state.prev_height = Some(size.height);
    }
    if flags.contains(StateFlags::POSITION)
      && let Ok(pos) = window.outer_position()
    {
      state.x = pos.x;
      state.y = pos.y;
      state.prev_x = Some(pos.x);
      state.prev_y = Some(pos.y);
    }
    if let Ok(scale) = window.scale_factor()
      && scale > 0.0
    {
      state.scale_factor = Some(scale);
    }
  }

  Ok(state)
}

/// Determines whether `window.show()` / `window.hide()` should be invoked during restore.
///
/// Only shows a window when [`StateFlags::VISIBLE`] is explicitly requested **and** the saved
/// state had `visible == true`. When `boot_config_visible` is `Some(false)` (e.g., `visible: false`
/// in `tauri.conf.json`) and restoring with default flags, this always returns `None`.
pub(crate) fn compute_visibility_action(
  flags: StateFlags,
  saved_visible: bool,
  _config_visible: Option<bool>,
) -> Option<bool> {
  if !flags.contains(StateFlags::VISIBLE) {
    return None;
  }
  Some(saved_visible)
}

/// Clamps saved `(x, y, width, height)` against `monitors`, scaling for DPI changes when
/// `saved_scale_factor` differs from the target monitor's scale factor.
pub(crate) fn clamp_geometry_to_monitors(
  x: i32,
  y: i32,
  width: u32,
  height: u32,
  saved_scale_factor: Option<f64>,
  monitors: &[MonitorBounds],
) -> (i32, i32, u32, u32) {
  if monitors.is_empty() {
    return (x, y, width, height);
  }

  let point_in_monitor = |px: i32, py: i32, m: &MonitorBounds| -> bool {
    let right = m.x.saturating_add_unsigned(m.width);
    let bottom = m.y.saturating_add_unsigned(m.height);
    px >= m.x && px < right && py >= m.y && py < bottom
  };

  let center_x = x.saturating_add_unsigned(width / 2);
  let titlebar_y = y.saturating_add(10);

  // Check whether the titlebar grab point resides inside a connected monitor's work area.
  let matched_monitor = monitors
    .iter()
    .find(|m| point_in_monitor(x, y, m) || point_in_monitor(center_x, titlebar_y, m));

  if let Some(target) = matched_monitor {
    let (scaled_w, scaled_h) = scale_dimensions(width, height, saved_scale_factor, target);
    let clamped_w = clamp_dim(scaled_w, target.width);
    let clamped_h = clamp_dim(scaled_h, target.height);
    let clamped_y = y.max(target.y);
    return (x, clamped_y, clamped_w, clamped_h);
  }

  // Fallback to the primary (first) monitor and clamp completely inside its work area.
  let target = &monitors[0];
  let (scaled_w, scaled_h) = scale_dimensions(width, height, saved_scale_factor, target);
  let clamped_w = clamp_dim(scaled_w, target.width);
  let clamped_h = clamp_dim(scaled_h, target.height);

  let max_x = target.x.saturating_add_unsigned(target.width.saturating_sub(clamped_w));
  let max_y = target.y.saturating_add_unsigned(target.height.saturating_sub(clamped_h));

  let clamped_x = x.clamp(target.x, max_x.max(target.x));
  let clamped_y = y.clamp(target.y, max_y.max(target.y));

  (clamped_x, clamped_y, clamped_w, clamped_h)
}

fn scale_dimensions(
  width: u32,
  height: u32,
  saved_scale_factor: Option<f64>,
  target: &MonitorBounds,
) -> (u32, u32) {
  if let Some(saved_sf) = saved_scale_factor
    && saved_sf > 0.0
    && target.scale_factor > 0.0
    && (saved_sf - target.scale_factor).abs() > 0.01
  {
    let ratio = target.scale_factor / saved_sf;
    let w = if width > 0 {
      ((width as f64) * ratio).round().max(1.0) as u32
    } else {
      0
    };
    let h = if height > 0 {
      ((height as f64) * ratio).round().max(1.0) as u32
    } else {
      0
    };
    (w, h)
  } else {
    (width, height)
  }
}

fn clamp_dim(value: u32, max_value: u32) -> u32 {
  if max_value > 0 && value > max_value {
    max_value
  } else {
    value
  }
}

pub(crate) fn compute_restore_plan(
  saved: &WindowState,
  flags: StateFlags,
  config_visible: Option<bool>,
  monitors: &[MonitorBounds],
) -> RestorePlan {
  let raw_w = saved.prev_width.filter(|_| saved.maximized).unwrap_or(saved.width);
  let raw_h = saved.prev_height.filter(|_| saved.maximized).unwrap_or(saved.height);
  let raw_x = saved.prev_x.filter(|_| saved.maximized).unwrap_or(saved.x);
  let raw_y = saved.prev_y.filter(|_| saved.maximized).unwrap_or(saved.y);

  let (clamped_x, clamped_y, clamped_w, clamped_h) =
    clamp_geometry_to_monitors(raw_x, raw_y, raw_w, raw_h, saved.scale_factor, monitors);

  let size = if flags.contains(StateFlags::SIZE) && clamped_w > 0 && clamped_h > 0 {
    Some(PhysicalSize::new(clamped_w, clamped_h))
  } else {
    None
  };

  let position = if flags.contains(StateFlags::POSITION) {
    Some(PhysicalPosition::new(clamped_x, clamped_y))
  } else {
    None
  };

  RestorePlan {
    size,
    position,
    maximize: flags.contains(StateFlags::MAXIMIZED) && saved.maximized,
    fullscreen: flags.contains(StateFlags::FULLSCREEN) && saved.fullscreen,
    decorated: flags
      .contains(StateFlags::DECORATIONS)
      .then_some(saved.decorated),
    visibility: compute_visibility_action(flags, saved.visible, config_visible),
  }
}

fn apply_restore_plan<R: Runtime>(window: &Window<R>, plan: &RestorePlan) -> crate::Result<()> {
  if let Some(decorated) = plan.decorated {
    window.set_decorations(decorated)?;
  }
  if let Some(size) = plan.size {
    window.set_size(size)?;
  }
  if let Some(position) = plan.position {
    window.set_position(position)?;
  }
  if plan.maximize {
    window.maximize()?;
  }
  if plan.fullscreen {
    window.set_fullscreen(true)?;
  }
  match plan.visibility {
    Some(true) => window.show()?,
    Some(false) => window.hide()?,
    None => {}
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::test::{MockRuntime, mock_builder, mock_context, noop_assets};
  use tauri_runtime::dpi::PhysicalRect;

  #[test]
  fn state_serialization_roundtrip() {
    let mut map = HashMap::new();
    map.insert(
      "main".to_string(),
      WindowState {
        maximized: true,
        fullscreen: false,
        decorated: true,
        visible: false,
        width: 1440,
        height: 900,
        x: 120,
        y: 80,
        prev_x: Some(120),
        prev_y: Some(80),
        prev_width: Some(1440),
        prev_height: Some(900),
        scale_factor: Some(2.0),
      },
    );

    let json = serde_json::to_string(&map).expect("serialize window state");
    let decoded: HashMap<String, WindowState> =
      serde_json::from_str(&json).expect("deserialize window state");
    assert_eq!(decoded, map);

    // Partial JSON uses defaults cleanly.
    let partial: WindowState = serde_json::from_str(r#"{"width":800,"height":600}"#).unwrap();
    assert_eq!(partial.width, 800);
    assert_eq!(partial.height, 600);
    assert!(partial.decorated);
    assert!(partial.visible);
    assert!(!partial.maximized);
  }

  #[test]
  fn state_flags_serde_and_default_omit_visible() {
    assert!(!StateFlags::DEFAULT.contains(StateFlags::VISIBLE));
    assert!(StateFlags::DEFAULT.contains(StateFlags::SIZE));
    assert!(StateFlags::DEFAULT.contains(StateFlags::POSITION));
    assert!(StateFlags::DEFAULT.contains(StateFlags::MAXIMIZED));
    assert!(StateFlags::ALL.contains(StateFlags::VISIBLE));

    let bits = serde_json::to_value(StateFlags::DEFAULT).unwrap();
    let parsed: StateFlags = serde_json::from_value(bits).unwrap();
    assert_eq!(parsed, StateFlags::DEFAULT);
  }

  #[test]
  fn monitor_bounds_clamping_handles_disconnected_monitor_and_dpi() {
    let primary = MonitorBounds {
      x: 0,
      y: 25,
      width: 1920,
      height: 1055,
      scale_factor: 1.0,
    };

    // Window previously on a disconnected second monitor to the right (x=2500).
    let (x, y, w, h) = clamp_geometry_to_monitors(2500, 120, 1440, 900, Some(1.0), &[primary]);
    assert_eq!((x, y, w, h), (480, 120, 1440, 900));

    // Window larger than primary monitor gets clamped to work area size and origin.
    let (x, y, w, h) = clamp_geometry_to_monitors(-500, -100, 2560, 1440, Some(1.0), &[primary]);
    assert_eq!((x, y, w, h), (0, 25, 1920, 1055));

    // Window on an active monitor with matching DPI keeps exact placement.
    let (x, y, w, h) = clamp_geometry_to_monitors(100, 100, 1200, 800, Some(1.0), &[primary]);
    assert_eq!((x, y, w, h), (100, 100, 1200, 800));

    // Window saved at 1x DPI restored onto a 2x DPI monitor scales dimensions and clamps.
    let hidpi = MonitorBounds {
      x: 0,
      y: 50,
      width: 3000,
      height: 1800,
      scale_factor: 2.0,
    };
    let (x, y, w, h) = clamp_geometry_to_monitors(100, 100, 1000, 600, Some(1.0), &[hidpi]);
    assert_eq!((x, y, w, h), (100, 100, 2000, 1200));

    // Empty monitor list leaves geometry intact without panicking.
    let (x, y, w, h) = clamp_geometry_to_monitors(2500, 120, 1440, 900, Some(1.0), &[]);
    assert_eq!((x, y, w, h), (2500, 120, 1440, 900));

    // Conversion from tauri::Monitor uses work area.
    let tauri_monitor = Monitor::from(tauri_runtime::monitor::Monitor {
      name: Some("Primary".into()),
      size: PhysicalSize::new(1920, 1080),
      position: PhysicalPosition::new(0, 0),
      work_area: PhysicalRect {
        position: PhysicalPosition::new(0, 25),
        size: PhysicalSize::new(1920, 1055),
      },
      scale_factor: 2.0,
    });
    let bounds = MonitorBounds::from(&tauri_monitor);
    assert_eq!(bounds.y, 25);
    assert_eq!(bounds.height, 1055);
    assert_eq!(bounds.scale_factor, 2.0);
  }

  #[test]
  fn visible_false_is_preserved_at_boot() {
    let saved_visible_state = WindowState {
      maximized: true,
      fullscreen: false,
      decorated: true,
      visible: true,
      width: 1440,
      height: 900,
      x: 100,
      y: 100,
      ..Default::default()
    };

    // Default flags never show a hidden boot window even if saved state was visible.
    let plan_default =
      compute_restore_plan(&saved_visible_state, StateFlags::DEFAULT, Some(false), &[]);
    assert_eq!(plan_default.visibility, None);
    assert!(plan_default.maximize);
    assert_eq!(plan_default.size, Some(PhysicalSize::new(1440, 900)));
    assert_eq!(plan_default.position, Some(PhysicalPosition::new(100, 100)));

    // Explicit VISIBLE flag with saved visible=false keeps visibility false (never calls show).
    let saved_hidden = WindowState {
      visible: false,
      width: 1200,
      height: 800,
      ..Default::default()
    };
    let plan_hidden = compute_restore_plan(&saved_hidden, StateFlags::ALL, Some(false), &[]);
    assert_eq!(plan_hidden.visibility, Some(false));

    // Only explicit VISIBLE + saved visible=true requests show().
    let plan_explicit_show =
      compute_restore_plan(&saved_visible_state, StateFlags::ALL, Some(true), &[]);
    assert_eq!(plan_explicit_show.visibility, Some(true));
  }

  #[test]
  fn mock_app_window_ext_restore_and_save() {
    let app = mock_builder()
      .plugin(
        plugin::Builder::new()
          .with_filename("ctauri-test-nonexistent-window-state.json")
          .build::<MockRuntime>(),
      )
      .build(mock_context::<MockRuntime, _>(noop_assets()))
      .expect("build mock app");
    let window = crate::WebviewWindowBuilder::new(&app, "main", Default::default())
      .build()
      .expect("build mock window");

    window.restore_state(StateFlags::DEFAULT).unwrap();
    app.app_handle().restore_state_current(StateFlags::DEFAULT).unwrap();
  }
}
