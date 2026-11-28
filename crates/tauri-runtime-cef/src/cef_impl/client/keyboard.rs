// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use cef::*;

use crate::macros::wrap_with_args;

#[cfg(target_os = "linux")]
type CefOsEvent<'a> = Option<&'a mut cef::sys::XEvent>;
#[cfg(target_os = "macos")]
type CefOsEvent<'a> = *mut u8;
#[cfg(windows)]
type CefOsEvent<'a> = Option<&'a mut cef::sys::MSG>;

const VK_R: i32 = 0x52;
const VK_I: i32 = 0x49;
const VK_F5: i32 = 116;
const VK_F12: i32 = 123;

fn owns_browser_id(
  frame_navigation_state: &crate::FrameNavigationState,
  browser_id: Option<i32>,
) -> bool {
  browser_id.is_some_and(|id| frame_navigation_state.has_browser_id(id))
}

fn should_block_pre_key_event(
  devtools_enabled: bool,
  reload_hotkeys_enabled: bool,
  frame_navigation_state: &crate::FrameNavigationState,
  browser_id: Option<i32>,
  event: Option<&KeyEvent>,
  is_macos: bool,
) -> bool {
  let Some(event) = event else {
    return false;
  };

  use cef::sys::{cef_event_flags_t, cef_key_event_type_t};
  let keydown_type: cef::KeyEventType = cef_key_event_type_t::KEYEVENT_RAWKEYDOWN.into();
  if event.type_ != keydown_type {
    return false;
  }

  #[cfg(windows)]
  let modifiers = event.modifiers as i32;
  #[cfg(not(windows))]
  let modifiers = event.modifiers;

  let ctrl = (modifiers & cef_event_flags_t::EVENTFLAG_CONTROL_DOWN.0) != 0;
  let shift = (modifiers & cef_event_flags_t::EVENTFLAG_SHIFT_DOWN.0) != 0;
  let alt = (modifiers & cef_event_flags_t::EVENTFLAG_ALT_DOWN.0) != 0;
  let meta = (modifiers & cef_event_flags_t::EVENTFLAG_COMMAND_DOWN.0) != 0;
  let key_code = event.windows_key_code;

  // If devtools is disabled, block devtools keyboard shortcuts.
  if !devtools_enabled {
    if key_code == VK_F12 {
      return true;
    }
    if !is_macos && key_code == VK_I && ctrl && shift {
      return true;
    }
    if is_macos && key_code == VK_I && meta && alt {
      return true;
    }
  }

  // If reload hotkeys are disabled, block reload shortcuts only on browsers owned
  // by this webview so DevTools popups keep working normally.
  if !reload_hotkeys_enabled && owns_browser_id(frame_navigation_state, browser_id) {
    // F5 and Ctrl+F5 (avoid Cmd+F5 on macOS, which toggles VoiceOver).
    if key_code == VK_F5 && !alt && !meta {
      return true;
    }
    // Ctrl+R / Ctrl+Shift+R on Windows/Linux.
    if !is_macos && key_code == VK_R && ctrl && !alt && !meta {
      return true;
    }
    // Cmd+R / Cmd+Shift+R / Cmd+Opt+R on macOS.
    if is_macos && key_code == VK_R && meta && !ctrl {
      return true;
    }
  }

  false
}

wrap_with_args! {
  wrap_keyboard_handler => TauriCefKeyboardHandlerArgs;

  pub struct TauriCefKeyboardHandler {
    devtools_enabled: bool,
    reload_hotkeys_enabled: bool,
    frame_navigation_state: crate::FrameNavigationState,
  }

  impl KeyboardHandler {
    fn on_pre_key_event(
      &self,
      browser: Option<&mut Browser>,
      event: Option<&KeyEvent>,
      _os_event: CefOsEvent<'_>,
      is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
    ) -> ::std::os::raw::c_int {
      let browser_id = browser.map(|browser| browser.identifier());
      if should_block_pre_key_event(
        self.devtools_enabled,
        self.reload_hotkeys_enabled,
        &self.frame_navigation_state,
        browser_id,
        event,
        cfg!(target_os = "macos"),
      ) {
        if let Some(is_keyboard_shortcut) = is_keyboard_shortcut {
          *is_keyboard_shortcut = 1;
        }
        return 1;
      }

      0
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use cef::sys::{cef_event_flags_t, cef_key_event_type_t};

  #[cfg(windows)]
  const fn flag(f: cef_event_flags_t) -> u32 {
    f.0 as u32
  }

  #[cfg(not(windows))]
  const fn flag(f: cef_event_flags_t) -> u32 {
    f.0
  }

  fn key_event(type_: cef_key_event_type_t, windows_key_code: i32, modifiers: u32) -> KeyEvent {
    KeyEvent {
      type_: type_.into(),
      windows_key_code,
      modifiers,
      ..Default::default()
    }
  }

  fn owned_state(browser_id: i32) -> crate::FrameNavigationState {
    let state = crate::FrameNavigationState::new();
    state.on_frame_event(&crate::FrameEvent {
      browser_id,
      frame_id: "main".to_string(),
      is_main: true,
      kind: crate::FrameEventKind::Created,
    });
    state
  }

  #[test]
  fn allows_reload_shortcuts_when_enabled() {
    let state = owned_state(1);
    let ctrl = flag(cef_event_flags_t::EVENTFLAG_CONTROL_DOWN);
    let shift = flag(cef_event_flags_t::EVENTFLAG_SHIFT_DOWN);
    let cmd = flag(cef_event_flags_t::EVENTFLAG_COMMAND_DOWN);
    let alt = flag(cef_event_flags_t::EVENTFLAG_ALT_DOWN);

    for (event, is_macos) in [
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, 0), false),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, ctrl), false),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl), false),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl | shift), false),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, 0), true),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd), true),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd | shift), true),
      (key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd | alt), true),
    ] {
      assert!(!should_block_pre_key_event(
        true,
        true,
        &state,
        Some(1),
        Some(&event),
        is_macos,
      ));
    }
  }

  #[test]
  fn blocks_reload_shortcuts_on_owned_browser_when_disabled() {
    let state = owned_state(1);
    let ctrl = flag(cef_event_flags_t::EVENTFLAG_CONTROL_DOWN);
    let shift = flag(cef_event_flags_t::EVENTFLAG_SHIFT_DOWN);
    let cmd = flag(cef_event_flags_t::EVENTFLAG_COMMAND_DOWN);
    let alt = flag(cef_event_flags_t::EVENTFLAG_ALT_DOWN);

    // Windows / Linux reload shortcuts.
    for event in [
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, 0),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, ctrl),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl | shift),
    ] {
      assert!(should_block_pre_key_event(
        true,
        false,
        &state,
        Some(1),
        Some(&event),
        false,
      ));
    }

    // macOS reload shortcuts.
    for event in [
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, 0),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, ctrl),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd | shift),
      key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd | alt),
    ] {
      assert!(should_block_pre_key_event(
        true,
        false,
        &state,
        Some(1),
        Some(&event),
        true,
      ));
    }

    // Non-reload keys, keyup events, and unrelated modifier combinations pass through.
    let keyup_f5 = key_event(cef_key_event_type_t::KEYEVENT_KEYUP, VK_F5, 0);
    let plain_r = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, 0);
    let ctrl_r_on_macos = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl);
    let cmd_f5_on_macos = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, cmd);

    assert!(!should_block_pre_key_event(true, false, &state, Some(1), Some(&keyup_f5), false));
    assert!(!should_block_pre_key_event(true, false, &state, Some(1), Some(&plain_r), false));
    assert!(!should_block_pre_key_event(true, false, &state, Some(1), Some(&ctrl_r_on_macos), true));
    assert!(!should_block_pre_key_event(true, false, &state, Some(1), Some(&cmd_f5_on_macos), true));
  }

  #[test]
  fn passes_through_reload_shortcuts_on_non_owned_browsers() {
    let state = owned_state(1);
    let ctrl = flag(cef_event_flags_t::EVENTFLAG_CONTROL_DOWN);
    let cmd = flag(cef_event_flags_t::EVENTFLAG_COMMAND_DOWN);

    let f5 = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_F5, 0);
    let ctrl_r = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, ctrl);
    let cmd_r = key_event(cef_key_event_type_t::KEYEVENT_RAWKEYDOWN, VK_R, cmd);

    for foreign_browser in [Some(99), None] {
      assert!(!should_block_pre_key_event(
        true,
        false,
        &state,
        foreign_browser,
        Some(&f5),
        false,
      ));
      assert!(!should_block_pre_key_event(
        true,
        false,
        &state,
        foreign_browser,
        Some(&ctrl_r),
        false,
      ));
      assert!(!should_block_pre_key_event(
        true,
        false,
        &state,
        foreign_browser,
        Some(&cmd_r),
        true,
      ));
    }
  }
}
