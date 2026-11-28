// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Global keyboard shortcut registration and event handling.

use std::{
  collections::HashMap,
  fmt,
  sync::{Arc, Mutex},
};

pub use global_hotkey::HotKeyState;
use global_hotkey::{
  GlobalHotKeyEvent, GlobalHotKeyManager,
  hotkey::{Code, HotKey, Modifiers},
};
use serde::{Serialize, Serializer};

use crate::{AppHandle, Emitter, Manager, Runtime};

/// Built-in plugin setup and IPC commands for global shortcuts.
pub mod plugin;

/// Event name emitted to the frontend when a global shortcut is triggered.
pub const EVENT_NAME: &str = "global-shortcut://triggered";

type ShortcutCallback<R> = dyn Fn(&AppHandle<R>, &HotKey, ShortcutEvent) + Send + Sync + 'static;

/// Errors returned by global shortcut operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
  /// The provided shortcut string could not be parsed.
  #[error("invalid global shortcut `{0}`: {1}")]
  InvalidShortcut(String, String),
  /// Underlying `global-hotkey` error.
  #[error("global hotkey error: {0}")]
  GlobalHotkey(#[from] global_hotkey::Error),
  /// Shortcut is already registered by this application.
  #[error("global shortcut `{0}` is already registered")]
  AlreadyRegistered(String),
  /// Shortcut is not currently registered by this application.
  #[error("global shortcut `{0}` is not registered")]
  NotRegistered(String),
  /// Failed to initialize the global hotkey manager.
  #[error("global hotkey manager is unavailable: {0}")]
  ManagerUnavailable(String),
  /// Tauri runtime error.
  #[error(transparent)]
  Tauri(#[from] crate::Error),
}

impl Serialize for Error {
  fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
  where
    S: Serializer,
  {
    serializer.serialize_str(self.to_string().as_ref())
  }
}

impl From<Error> for crate::Error {
  fn from(error: Error) -> Self {
    crate::Error::Anyhow(anyhow::anyhow!(error))
  }
}

/// Result type for global shortcut operations.
pub type Result<T> = std::result::Result<T, Error>;

/// Key transition state of a [`ShortcutEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
pub enum ShortcutState {
  /// The shortcut key combination was pressed.
  Pressed,
  /// The shortcut key combination was released.
  Released,
}

impl From<HotKeyState> for ShortcutState {
  fn from(state: HotKeyState) -> Self {
    match state {
      HotKeyState::Pressed => Self::Pressed,
      HotKeyState::Released => Self::Released,
    }
  }
}

/// Event payload delivered when a registered global shortcut is triggered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutEvent {
  /// Unique identifier of the triggered [`HotKey`].
  pub id: u32,
  /// Key transition state (`Pressed` or `Released`).
  pub state: ShortcutState,
  /// Original shortcut string associated with the registration, if available.
  pub shortcut: Option<String>,
}

impl ShortcutEvent {
  /// Returns the unique identifier of the triggered [`HotKey`].
  pub fn id(&self) -> u32 {
    self.id
  }

  /// Returns the key transition state (`Pressed` or `Released`).
  pub fn state(&self) -> ShortcutState {
    self.state
  }

  /// Returns the original shortcut string if recorded.
  pub fn shortcut(&self) -> Option<&str> {
    self.shortcut.as_deref()
  }
}

/// Conversion trait for types that can be converted into a [`HotKey`] and optional raw label.
pub trait TryIntoShortcut {
  /// Converts `self` into a [`HotKey`] and an optional display/source string.
  fn try_into_shortcut(self) -> Result<(HotKey, String)>;
}

impl TryIntoShortcut for HotKey {
  fn try_into_shortcut(self) -> Result<(HotKey, String)> {
    let label = format!("{:?}", self);
    Ok((self, label))
  }
}

impl TryIntoShortcut for &HotKey {
  fn try_into_shortcut(self) -> Result<(HotKey, String)> {
    let label = format!("{:?}", self);
    Ok((*self, label))
  }
}

impl TryIntoShortcut for &str {
  fn try_into_shortcut(self) -> Result<(HotKey, String)> {
    let hotkey = parse_shortcut(self)?;
    Ok((hotkey, self.trim().to_string()))
  }
}

impl TryIntoShortcut for String {
  fn try_into_shortcut(self) -> Result<(HotKey, String)> {
    let hotkey = parse_shortcut(&self)?;
    let label = self.trim().to_string();
    Ok((hotkey, label))
  }
}

impl TryIntoShortcut for &String {
  fn try_into_shortcut(self) -> Result<(HotKey, String)> {
    self.as_str().try_into_shortcut()
  }
}

/// Parses a human-readable shortcut string such as `"CmdOrCtrl+Shift+P"` into a [`HotKey`].
///
/// Supported modifiers (case-insensitive):
/// - `Shift`
/// - `Ctrl`, `Control`
/// - `Alt`, `Option`
/// - `Cmd`, `Command`, `Super`, `Meta`
/// - `CmdOrCtrl`, `CommandOrControl`, `CommandOrCtrl`, `CmdOrControl`
///   (`Meta` on macOS, `Control` on Windows)
pub fn parse_shortcut(shortcut: &str) -> Result<HotKey> {
  let trimmed = shortcut.trim();
  if trimmed.is_empty() {
    return Err(Error::InvalidShortcut(
      shortcut.to_string(),
      "shortcut string cannot be empty".to_string(),
    ));
  }

  let (modifiers_str, key_str) = split_key_and_modifiers(trimmed, shortcut)?;
  let modifiers = parse_modifiers(modifiers_str, shortcut)?;
  let code = parse_code(key_str, shortcut)?;

  let mods = (!modifiers.is_empty()).then_some(modifiers);
  Ok(HotKey::new(mods, code))
}

fn split_key_and_modifiers<'a>(trimmed: &'a str, original: &str) -> Result<(&'a str, &'a str)> {
  match trimmed.rfind('+') {
    Some(pos) => {
      let raw_key = trimmed[pos + 1..].trim();
      if raw_key.is_empty() {
        // Handle shortcuts ending with `++` such as `"Ctrl++"`.
        let before = &trimmed[..pos];
        if let Some(mods_part) = before.strip_suffix('+') {
          Ok((mods_part.trim(), "+"))
        } else {
          Err(Error::InvalidShortcut(
            original.to_string(),
            "missing key after `+`".to_string(),
          ))
        }
      } else if trimmed[..pos].trim().is_empty() {
        Err(Error::InvalidShortcut(
          original.to_string(),
          "leading `+` without modifier".to_string(),
        ))
      } else {
        Ok((trimmed[..pos].trim(), raw_key))
      }
    }
    None => Ok(("", trimmed)),
  }
}

fn parse_modifiers(modifiers_str: &str, original: &str) -> Result<Modifiers> {
  let mut modifiers = Modifiers::empty();
  if modifiers_str.is_empty() {
    return Ok(modifiers);
  }

  for raw_token in modifiers_str.split('+') {
    let token = raw_token.trim();
    if token.is_empty() {
      return Err(Error::InvalidShortcut(
        original.to_string(),
        "empty modifier token".to_string(),
      ));
    }

    let flag = match token.to_ascii_uppercase().as_str() {
      "SHIFT" => Modifiers::SHIFT,
      "CTRL" | "CONTROL" => Modifiers::CONTROL,
      "ALT" | "OPTION" => Modifiers::ALT,
      "CMD" | "COMMAND" | "SUPER" | "META" => Modifiers::META,
      #[cfg(target_os = "macos")]
      "CMDORCTRL" | "COMMANDORCONTROL" | "COMMANDORCTRL" | "CMDORCONTROL" => Modifiers::META,
      #[cfg(not(target_os = "macos"))]
      "CMDORCTRL" | "COMMANDORCONTROL" | "COMMANDORCTRL" | "CMDORCONTROL" => Modifiers::CONTROL,
      _ => {
        return Err(Error::InvalidShortcut(
          original.to_string(),
          format!("unknown modifier `{token}`"),
        ));
      }
    };
    modifiers |= flag;
  }

  Ok(modifiers)
}

fn parse_code(key_str: &str, original: &str) -> Result<Code> {
  let token = key_str.trim();
  if token.is_empty() {
    return Err(Error::InvalidShortcut(
      original.to_string(),
      "missing key code".to_string(),
    ));
  }

  parse_named_code(token)
    .or_else(|| token.parse::<Code>().ok())
    .ok_or_else(|| {
      Error::InvalidShortcut(original.to_string(), format!("unsupported key `{token}`"))
    })
}

fn parse_named_code(token: &str) -> Option<Code> {
  use Code::*;

  let code = match token.to_ascii_uppercase().as_str() {
    "BACKQUOTE" | "BACKTICK" | "GRAVE" | "`" => Backquote,
    "BACKSLASH" | "\\" => Backslash,
    "BRACKETLEFT" | "[" => BracketLeft,
    "BRACKETRIGHT" | "]" => BracketRight,
    "COMMA" | "," => Comma,
    "DIGIT0" | "0" => Digit0,
    "DIGIT1" | "1" => Digit1,
    "DIGIT2" | "2" => Digit2,
    "DIGIT3" | "3" => Digit3,
    "DIGIT4" | "4" => Digit4,
    "DIGIT5" | "5" => Digit5,
    "DIGIT6" | "6" => Digit6,
    "DIGIT7" | "7" => Digit7,
    "DIGIT8" | "8" => Digit8,
    "DIGIT9" | "9" => Digit9,
    "EQUAL" | "PLUS" | "=" | "+" => Equal,
    "INTLBACKSLASH" => IntlBackslash,
    "INTLRO" => IntlRo,
    "INTLYEN" => IntlYen,
    "KEYA" | "A" => KeyA,
    "KEYB" | "B" => KeyB,
    "KEYC" | "C" => KeyC,
    "KEYD" | "D" => KeyD,
    "KEYE" | "E" => KeyE,
    "KEYF" | "F" => KeyF,
    "KEYG" | "G" => KeyG,
    "KEYH" | "H" => KeyH,
    "KEYI" | "I" => KeyI,
    "KEYJ" | "J" => KeyJ,
    "KEYK" | "K" => KeyK,
    "KEYL" | "L" => KeyL,
    "KEYM" | "M" => KeyM,
    "KEYN" | "N" => KeyN,
    "KEYO" | "O" => KeyO,
    "KEYP" | "P" => KeyP,
    "KEYQ" | "Q" => KeyQ,
    "KEYR" | "R" => KeyR,
    "KEYS" | "S" => KeyS,
    "KEYT" | "T" => KeyT,
    "KEYU" | "U" => KeyU,
    "KEYV" | "V" => KeyV,
    "KEYW" | "W" => KeyW,
    "KEYX" | "X" => KeyX,
    "KEYY" | "Y" => KeyY,
    "KEYZ" | "Z" => KeyZ,
    "MINUS" | "-" => Minus,
    "PERIOD" | "." => Period,
    "QUOTE" | "APOSTROPHE" | "'" => Quote,
    "SEMICOLON" | ";" => Semicolon,
    "SLASH" | "/" => Slash,
    "ALTLEFT" => AltLeft,
    "ALTRIGHT" => AltRight,
    "BACKSPACE" => Backspace,
    "CAPSLOCK" => CapsLock,
    "CONTROLLEFT" => ControlLeft,
    "CONTROLRIGHT" => ControlRight,
    "ENTER" | "RETURN" => Enter,
    "METALEFT" => MetaLeft,
    "METARIGHT" => MetaRight,
    "SHIFTLEFT" => ShiftLeft,
    "SHIFTRIGHT" => ShiftRight,
    "SPACE" => Space,
    "TAB" => Tab,
    "DELETE" => Delete,
    "END" => End,
    "HELP" => Help,
    "HOME" => Home,
    "INSERT" => Insert,
    "PAGEDOWN" => PageDown,
    "PAGEUP" => PageUp,
    "PRINTSCREEN" => PrintScreen,
    "SCROLLLOCK" => ScrollLock,
    "ARROWDOWN" | "DOWN" => ArrowDown,
    "ARROWLEFT" | "LEFT" => ArrowLeft,
    "ARROWRIGHT" | "RIGHT" => ArrowRight,
    "ARROWUP" | "UP" => ArrowUp,
    "CONTEXTMENU" | "MENU" | "APPS" => ContextMenu,
    "NUMLOCK" => NumLock,
    "NUMPAD0" | "NUM0" => Numpad0,
    "NUMPAD1" | "NUM1" => Numpad1,
    "NUMPAD2" | "NUM2" => Numpad2,
    "NUMPAD3" | "NUM3" => Numpad3,
    "NUMPAD4" | "NUM4" => Numpad4,
    "NUMPAD5" | "NUM5" => Numpad5,
    "NUMPAD6" | "NUM6" => Numpad6,
    "NUMPAD7" | "NUM7" => Numpad7,
    "NUMPAD8" | "NUM8" => Numpad8,
    "NUMPAD9" | "NUM9" => Numpad9,
    "NUMPADADD" | "NUMADD" | "NUMPADPLUS" | "NUMPLUS" => NumpadAdd,
    "NUMPADDECIMAL" | "NUMDECIMAL" => NumpadDecimal,
    "NUMPADDIVIDE" | "NUMDIVIDE" => NumpadDivide,
    "NUMPADENTER" | "NUMENTER" => NumpadEnter,
    "NUMPADEQUAL" | "NUMEQUAL" => NumpadEqual,
    "NUMPADMULTIPLY" | "NUMMULTIPLY" => NumpadMultiply,
    "NUMPADSUBTRACT" | "NUMSUBTRACT" => NumpadSubtract,
    "ESCAPE" | "ESC" => Escape,
    "PAUSE" | "PAUSEBREAK" => Pause,
    "MEDIAPLAYPAUSE" => MediaPlayPause,
    "MEDIASTOP" => MediaStop,
    "MEDIATRACKNEXT" | "MEDIANEXTTRACK" => MediaTrackNext,
    "MEDIATRACKPREVIOUS" | "MEDIAPREVIOUSTRACK" => MediaTrackPrevious,
    "AUDIOVOLUMEDOWN" | "VOLUMEDOWN" => AudioVolumeDown,
    "AUDIOVOLUMEUP" | "VOLUMEUP" => AudioVolumeUp,
    "AUDIOVOLUMEMUTE" | "VOLUMEMUTE" => AudioVolumeMute,
    "F1" => F1,
    "F2" => F2,
    "F3" => F3,
    "F4" => F4,
    "F5" => F5,
    "F6" => F6,
    "F7" => F7,
    "F8" => F8,
    "F9" => F9,
    "F10" => F10,
    "F11" => F11,
    "F12" => F12,
    "F13" => F13,
    "F14" => F14,
    "F15" => F15,
    "F16" => F16,
    "F17" => F17,
    "F18" => F18,
    "F19" => F19,
    "F20" => F20,
    "F21" => F21,
    "F22" => F22,
    "F23" => F23,
    "F24" => F24,
    "F25" => F25,
    "F26" => F26,
    "F27" => F27,
    "F28" => F28,
    "F29" => F29,
    "F30" => F30,
    "F31" => F31,
    "F32" => F32,
    "F33" => F33,
    "F34" => F34,
    "F35" => F35,
    _ => return None,
  };

  Some(code)
}

struct RegisteredShortcut<R: Runtime> {
  hotkey: HotKey,
  label: String,
  handler: Option<Arc<ShortcutCallback<R>>>,
}

/// Manages system-wide global keyboard shortcuts.
pub struct GlobalShortcut<R: Runtime> {
  app_handle: AppHandle<R>,
  manager: Arc<Mutex<Option<GlobalHotKeyManager>>>,
  registered: Mutex<HashMap<u32, RegisteredShortcut<R>>>,
}

impl<R: Runtime> fmt::Debug for GlobalShortcut<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("GlobalShortcut").finish_non_exhaustive()
  }
}

impl<R: Runtime> GlobalShortcut<R> {
  pub(crate) fn new(app_handle: AppHandle<R>) -> Self {
    let initial_manager = GlobalHotKeyManager::new().ok();
    Self {
      app_handle,
      manager: Arc::new(Mutex::new(initial_manager)),
      registered: Mutex::new(HashMap::new()),
    }
  }

  fn with_manager_on_main_thread<T, F>(&self, f: F) -> Result<T>
  where
    F: FnOnce(&GlobalHotKeyManager) -> Result<T> + Send + 'static,
    T: Send + 'static,
  {
    let manager = Arc::clone(&self.manager);
    self
      .app_handle
      .run_on_main_thread_blocking(move || {
        let mut guard = manager.lock().unwrap();
        if guard.is_none() {
          let created = GlobalHotKeyManager::new()
            .map_err(|e| Error::ManagerUnavailable(e.to_string()))?;
          *guard = Some(created);
        }
        let mgr = guard
          .as_ref()
          .ok_or_else(|| Error::ManagerUnavailable("manager missing".to_string()))?;
        f(mgr)
      })
      .map_err(Error::from)?
  }

  pub(crate) fn register_with_id<S: TryIntoShortcut>(&self, shortcut: S) -> Result<u32> {
    let (hotkey, label) = shortcut.try_into_shortcut()?;
    let id = hotkey.id();

    {
      let guard = self.registered.lock().unwrap();
      if guard.contains_key(&id) {
        return Err(Error::AlreadyRegistered(label));
      }
    }

    self.with_manager_on_main_thread(move |mgr| {
      mgr.register(hotkey)?;
      Ok(())
    })?;

    let mut guard = self.registered.lock().unwrap();
    guard.insert(
      id,
      RegisteredShortcut {
        hotkey,
        label,
        handler: None,
      },
    );
    Ok(id)
  }

  /// Registers a global shortcut with the operating system.
  pub fn register<S: TryIntoShortcut>(&self, shortcut: S) -> Result<()> {
    self.register_with_id(shortcut).map(|_| ())
  }

  /// Registers a global shortcut (if not already registered) and attaches a callback handler.
  pub fn on_shortcut<S, F>(&self, shortcut: S, handler: F) -> Result<()>
  where
    S: TryIntoShortcut,
    F: Fn(&AppHandle<R>, &HotKey, ShortcutEvent) + Send + Sync + 'static,
  {
    let (hotkey, label) = shortcut.try_into_shortcut()?;
    let id = hotkey.id();
    let handler: Arc<ShortcutCallback<R>> = Arc::new(handler);

    let already_registered = {
      let guard = self.registered.lock().unwrap();
      guard.contains_key(&id)
    };

    if !already_registered {
      self.with_manager_on_main_thread(move |mgr| {
        mgr.register(hotkey)?;
        Ok(())
      })?;
    }

    let mut guard = self.registered.lock().unwrap();
    match guard.get_mut(&id) {
      Some(entry) => {
        entry.handler = Some(handler);
      }
      None => {
        guard.insert(
          id,
          RegisteredShortcut {
            hotkey,
            label,
            handler: Some(handler),
          },
        );
      }
    }
    Ok(())
  }

  /// Unregisters a previously registered global shortcut.
  pub fn unregister<S: TryIntoShortcut>(&self, shortcut: S) -> Result<()> {
    let (hotkey, label) = shortcut.try_into_shortcut()?;
    let id = hotkey.id();

    let exists = {
      let guard = self.registered.lock().unwrap();
      guard.contains_key(&id)
    };

    if !exists {
      return Err(Error::NotRegistered(label));
    }

    self.with_manager_on_main_thread(move |mgr| {
      mgr.unregister(hotkey)?;
      Ok(())
    })?;

    self.registered.lock().unwrap().remove(&id);
    Ok(())
  }

  /// Unregisters all global shortcuts registered by this application.
  pub fn unregister_all(&self) -> Result<()> {
    let hotkeys: Vec<HotKey> = {
      let guard = self.registered.lock().unwrap();
      guard.values().map(|entry| entry.hotkey).collect()
    };

    if hotkeys.is_empty() {
      return Ok(());
    }

    self.with_manager_on_main_thread(move |mgr| {
      mgr.unregister_all(&hotkeys)?;
      Ok(())
    })?;

    self.registered.lock().unwrap().clear();
    Ok(())
  }

  /// Returns whether the given shortcut is currently registered by this application.
  pub fn is_registered<S: TryIntoShortcut>(&self, shortcut: S) -> Result<bool> {
    let (hotkey, _) = shortcut.try_into_shortcut()?;
    let guard = self.registered.lock().unwrap();
    Ok(guard.contains_key(&hotkey.id()))
  }

  pub(crate) fn handle_event(&self, raw_event: GlobalHotKeyEvent) {
    let snapshot = {
      let guard = self.registered.lock().unwrap();
      guard.get(&raw_event.id).map(|entry| {
        (
          entry.hotkey,
          entry.label.clone(),
          entry.handler.as_ref().map(Arc::clone),
        )
      })
    };

    let event = ShortcutEvent {
      id: raw_event.id,
      state: raw_event.state.into(),
      shortcut: snapshot.as_ref().map(|(_, label, _)| label.clone()),
    };

    if let Some((hotkey, _, maybe_handler)) = snapshot
      && let Some(handler) = maybe_handler
    {
      handler(&self.app_handle, &hotkey, event.clone());
    }

    let _ = self.app_handle.emit(EVENT_NAME, event);
  }
}

/// Extension trait adding [`GlobalShortcutExt::global_shortcut`] to Tauri managers.
pub trait GlobalShortcutExt<R: Runtime> {
  /// Returns the global shortcut manager for this application.
  fn global_shortcut(&self) -> &GlobalShortcut<R>;
}

impl<R: Runtime, T: Manager<R>> GlobalShortcutExt<R> for T {
  fn global_shortcut(&self) -> &GlobalShortcut<R> {
    self.state::<GlobalShortcut<R>>().inner()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_cmd_or_ctrl_shift_p() {
    let hotkey = parse_shortcut("CmdOrCtrl+Shift+P").expect("valid shortcut");
    #[cfg(target_os = "macos")]
    let expected_mods = Modifiers::META | Modifiers::SHIFT;
    #[cfg(not(target_os = "macos"))]
    let expected_mods = Modifiers::CONTROL | Modifiers::SHIFT;

    assert_eq!(hotkey, HotKey::new(Some(expected_mods), Code::KeyP));
  }

  #[test]
  fn parse_case_insensitive_and_whitespace() {
    let hotkey = parse_shortcut("  alt + option + ctrl + return  ").expect("valid shortcut");
    let expected = HotKey::new(Some(Modifiers::ALT | Modifiers::CONTROL), Code::Enter);
    assert_eq!(hotkey, expected);
  }

  #[test]
  fn parse_single_key_and_function_keys() {
    assert_eq!(
      parse_shortcut("F12").unwrap(),
      HotKey::new(None, Code::F12)
    );
    assert_eq!(
      parse_shortcut("Space").unwrap(),
      HotKey::new(None, Code::Space)
    );
    assert_eq!(
      parse_shortcut("Shift+Digit5").unwrap(),
      HotKey::new(Some(Modifiers::SHIFT), Code::Digit5)
    );
    assert_eq!(
      parse_shortcut("Ctrl+5").unwrap(),
      HotKey::new(Some(Modifiers::CONTROL), Code::Digit5)
    );
    assert_eq!(
      parse_shortcut("Ctrl++").unwrap(),
      HotKey::new(Some(Modifiers::CONTROL), Code::Equal)
    );
  }

  #[test]
  fn parse_invalid_shortcuts() {
    assert!(parse_shortcut("").is_err());
    assert!(parse_shortcut("   ").is_err());
    assert!(parse_shortcut("Ctrl+").is_err());
    assert!(parse_shortcut("+P").is_err());
    assert!(parse_shortcut("UnknownMod+P").is_err());
    assert!(parse_shortcut("Ctrl+UnknownKey123").is_err());
    assert!(parse_shortcut("Ctrl++P").is_err());
  }
}
