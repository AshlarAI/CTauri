// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

#![allow(clippy::arc_with_non_send_sync)]
#![allow(clippy::too_many_arguments)]

mod cef_impl;
mod devtools;
mod dialog;
/// The `Last Version` breadcrumb in the root cache path, and what a rollback to an older CEF
/// does with the profile a newer one left there.
mod downgrade;
/// The diagnostic environment variables Chromium and CEF read, and the policy over them.
mod environment;
mod external_message_pump;
mod frame;
pub use dialog::{
  NativeDialogKind, NativeDialogObservation, NativeDialogSnapshot, NativeDialogToken,
};
pub use environment::DebugEnvironment;
mod frame_navigation;
/// The languages the user asked their operating system for.
mod locale;
mod macros;
pub mod mcp_bridge;
mod offscreen;
pub use offscreen::{CursorHandler, Offscreen, OffscreenView};
mod platform;
mod popup;
mod runtime;
// `SandboxPolicy` itself is public API and lives in `runtime`; this module holds the
// decision behind it.
mod sandbox;
mod shutdown_guard;
/// Helpers for the Chromium command line the runtime hands to CEF.
mod switches;
mod tauri_ext;
mod webview;
pub use devtools::{DevToolsMessageIdExhausted, allocate_devtools_message_id};
pub use mcp_bridge::{
  McpBridgeConfig, McpBridgeError, McpBridgeHandle, WebviewMcpBridgeExt, start_mcp_bridge,
  start_mcp_bridge_from_env,
};
pub use frame::{FrameEvent, FrameEventHandler, FrameEventKind};
pub use frame_navigation::{FrameNavigationState, NativeDocumentToken};
mod window;
mod window_builder;
mod window_handle;

pub use cef::sys::CEF_API_VERSION_LAST;
#[cfg(target_os = "macos")]
pub use platform::macos::setup_application as prepare_macos_application;
pub use runtime::*;
pub use sandbox::{has_windows_sandbox_info, set_windows_sandbox_info};
pub use shutdown_guard::{
  clear_forced_shutdown_handler, is_shutdown_blocked, set_forced_shutdown_handler,
  set_shutdown_block_reason, shutdown_block_reason,
};
pub use tauri_ext::*;
/// Marks the application entry point so non-browser CEF processes (renderer, GPU, ...) are handled.
pub use tauri_macros::cef_entry_point;
pub use webview::*;
pub use window::{CefWindowDispatcher, NativeWindowToken};
pub use window_builder::WindowBuilderWrapper;

/// Exports CEF's Windows `RunWinMain` DLL entry point for `bootstrap.exe`-hosted builds.
///
/// Invoke this macro in the application's library crate (`cdylib` + `rlib`) with the entry
/// function (such as `run`). When packaged with CEF's `bootstrap.exe`, Windows launches the
/// host executable which loads the application DLL, calls `RunWinMain` with Chromium's
/// `sandbox_info` broker pointer, and delegates to [`run_win_main`].
///
/// On non-Windows targets this macro expands to nothing so `#[cef_entry_point]` on `main()`
/// and cross-platform builds remain unaffected.
#[macro_export]
macro_rules! cef_win_dll_entry_point {
  ($entry:expr $(,)?) => {
    #[cfg(windows)]
    #[unsafe(no_mangle)]
    #[allow(non_snake_case)]
    pub unsafe extern "system" fn RunWinMain(
      _hinstance: *mut ::std::ffi::c_void,
      _lp_cmd_line: *mut u16,
      _n_cmd_show: i32,
      sandbox_info: *mut ::std::ffi::c_void,
      _cef_version_info: *mut ::std::ffi::c_void,
    ) -> i32 {
      // SAFETY: `sandbox_info` is provided by CEF's Windows `bootstrap.exe` host for the
      // lifetime of `RunWinMain`.
      unsafe { $crate::run_win_main(sandbox_info, $entry) }
    }
  };
}
