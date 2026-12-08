// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Cross-platform OS shutdown/restart protection state for CTauri + CEF.
//!
//! - **Windows**: backs `ShutdownBlockReasonCreate` / `ShutdownBlockReasonDestroy`
//!   and `WM_QUERYENDSESSION` veto, plus a fast synchronous flush callback on
//!   forced `WM_ENDSESSION`.
//! - **macOS**: balances `NSProcessInfo::disableSuddenTermination` /
//!   `enableSuddenTermination` and coordinates with `applicationShouldTerminate:`
//!   (`NSTerminateLater` -> `ExitRequested` -> `replyToApplicationShouldTerminate:`).

use std::sync::{Arc, Mutex};

type ForcedShutdownCallback = Arc<dyn Fn() + Send + Sync>;

static BLOCK_REASON: Mutex<Option<String>> = Mutex::new(None);
static FORCED_SHUTDOWN_HANDLER: Mutex<Option<ForcedShutdownCallback>> = Mutex::new(None);

fn normalize_reason(reason: Option<&str>) -> Option<String> {
  reason.and_then(|s| {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
  })
}

/// Sets or clears the OS shutdown/restart block reason.
///
/// Passing `Some("")` or whitespace-only text clears the active reason.
pub fn set_shutdown_block_reason(reason: Option<&str>) {
  let normalized = normalize_reason(reason);
  if let Ok(mut guard) = BLOCK_REASON.lock() {
    *guard = normalized.clone();
  }

  #[cfg(target_os = "macos")]
  crate::platform::macos::set_sudden_termination_disabled(normalized.is_some());

  #[cfg(windows)]
  crate::platform::windows::shutdown::apply_shutdown_block_reason(normalized.as_deref());
}

/// Returns the currently active OS shutdown/restart block reason, if any.
pub fn shutdown_block_reason() -> Option<String> {
  BLOCK_REASON.lock().ok().and_then(|guard| guard.clone())
}

/// Returns `true` when an OS shutdown/restart block reason is currently active.
pub fn is_shutdown_blocked() -> bool {
  BLOCK_REASON
    .lock()
    .map(|guard| guard.is_some())
    .unwrap_or(false)
}

/// Registers a fast synchronous callback invoked on Windows when the OS forces
/// session termination (`WM_ENDSESSION` with `wparam != 0`) right before the
/// process exits.
pub fn set_forced_shutdown_handler<F>(handler: F)
where
  F: Fn() + Send + Sync + 'static,
{
  if let Ok(mut guard) = FORCED_SHUTDOWN_HANDLER.lock() {
    *guard = Some(Arc::new(handler));
  }
}

/// Clears any registered forced-shutdown callback.
pub fn clear_forced_shutdown_handler() {
  if let Ok(mut guard) = FORCED_SHUTDOWN_HANDLER.lock() {
    *guard = None;
  }
}

/// Invokes the registered forced-shutdown callback, swallowing panics so
/// `WM_ENDSESSION` always completes cleanly.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn invoke_forced_shutdown_handler() {
  let handler = FORCED_SHUTDOWN_HANDLER
    .lock()
    .ok()
    .and_then(|guard| guard.clone());
  if let Some(handler) = handler {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
      handler();
    }));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::atomic::{AtomicUsize, Ordering};

  static TEST_LOCK: Mutex<()> = Mutex::new(());

  #[test]
  fn shutdown_block_reason_tracks_state_and_normalizes_empty_strings() {
    let _guard = TEST_LOCK.lock().unwrap();
    set_shutdown_block_reason(None);
    assert!(!is_shutdown_blocked());
    assert_eq!(shutdown_block_reason(), None);

    set_shutdown_block_reason(Some("  Active agent run in progress  "));
    assert!(is_shutdown_blocked());
    assert_eq!(
      shutdown_block_reason().as_deref(),
      Some("Active agent run in progress")
    );

    // Whitespace-only clears the block reason.
    set_shutdown_block_reason(Some("   "));
    assert!(!is_shutdown_blocked());
    assert_eq!(shutdown_block_reason(), None);
  }

  #[test]
  fn forced_shutdown_handler_runs_and_catches_panics() {
    let _guard = TEST_LOCK.lock().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);

    set_forced_shutdown_handler(move || {
      hits_clone.fetch_add(1, Ordering::SeqCst);
    });
    invoke_forced_shutdown_handler();
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Panics inside the callback must not unwind into wnd_proc.
    set_forced_shutdown_handler(|| {
      panic!("simulated flush panic");
    });
    invoke_forced_shutdown_handler();

    clear_forced_shutdown_handler();
  }
}
