// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::collections::HashMap;

/// Metadata for one of CTauri's 10 built-in native plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinPlugin {
  /// Plugin name used on the CLI (`tauri add <name>`).
  pub name: &'static str,
  /// Cargo feature name enabled directly on the `tauri` dependency.
  pub feature: &'static str,
  /// Rust module path exposed under `tauri`, e.g. `"tauri::dialog"`.
  pub rust_module: &'static str,
  /// Whether the plugin exposes frontend JS commands governed by ACL permissions.
  /// `false` for Rust-only / event-based plugins such as `single-instance`.
  pub has_js_acl: bool,
  /// Default ACL identifier added to `capabilities/default.json`, if applicable.
  pub default_permission: Option<&'static str>,
  /// TypeScript module import path under `@tauri-apps/api`, if applicable.
  pub ts_import: Option<&'static str>,
}

const BUILTIN_PLUGINS: &[BuiltinPlugin] = &[
  BuiltinPlugin {
    name: "dialog",
    feature: "dialog",
    rust_module: "tauri::dialog",
    has_js_acl: true,
    default_permission: Some("core:dialog:default"),
    ts_import: Some("@tauri-apps/api/dialog"),
  },
  BuiltinPlugin {
    name: "opener",
    feature: "opener",
    rust_module: "tauri::opener",
    has_js_acl: true,
    default_permission: Some("core:opener:default"),
    ts_import: Some("@tauri-apps/api/opener"),
  },
  BuiltinPlugin {
    name: "single-instance",
    feature: "single-instance",
    rust_module: "tauri::single_instance",
    has_js_acl: false,
    default_permission: None,
    ts_import: None,
  },
  BuiltinPlugin {
    name: "window-state",
    feature: "window-state",
    rust_module: "tauri::window_state",
    has_js_acl: true,
    default_permission: Some("core:window-state:default"),
    ts_import: Some("@tauri-apps/api/windowState"),
  },
  BuiltinPlugin {
    name: "notification",
    feature: "notification",
    rust_module: "tauri::notification",
    has_js_acl: true,
    default_permission: Some("core:notification:default"),
    ts_import: Some("@tauri-apps/api/notification"),
  },
  BuiltinPlugin {
    name: "clipboard-manager",
    feature: "clipboard-manager",
    rust_module: "tauri::clipboard_manager",
    has_js_acl: true,
    default_permission: Some("core:clipboard-manager:default"),
    ts_import: Some("@tauri-apps/api/clipboard"),
  },
  BuiltinPlugin {
    name: "global-shortcut",
    feature: "global-shortcut",
    rust_module: "tauri::global_shortcut",
    has_js_acl: true,
    default_permission: Some("core:global-shortcut:default"),
    ts_import: Some("@tauri-apps/api/globalShortcut"),
  },
  BuiltinPlugin {
    name: "deep-link",
    feature: "deep-link",
    rust_module: "tauri::deep_link",
    has_js_acl: true,
    default_permission: Some("core:deep-link:default"),
    ts_import: Some("@tauri-apps/api/deepLink"),
  },
  BuiltinPlugin {
    name: "autostart",
    feature: "autostart",
    rust_module: "tauri::autostart",
    has_js_acl: true,
    default_permission: Some("core:autostart:default"),
    ts_import: Some("@tauri-apps/api/autostart"),
  },
  BuiltinPlugin {
    name: "updater",
    feature: "updater",
    rust_module: "tauri::updater",
    has_js_acl: true,
    default_permission: Some("core:updater:default"),
    ts_import: Some("@tauri-apps/api/updater"),
  },
];

/// Returns the canonical list of CTauri's 10 built-in native plugins.
pub fn builtin_plugins() -> &'static [BuiltinPlugin] {
  BUILTIN_PLUGINS
}

/// Looks up a built-in CTauri native plugin by CLI name.
pub fn find_builtin_plugin(name: &str) -> Option<&'static BuiltinPlugin> {
  BUILTIN_PLUGINS.iter().find(|p| p.name == name)
}

#[derive(Default)]
pub struct PluginMetadata {
  pub desktop_only: bool,
  pub mobile_only: bool,
  pub rust_only: bool,
  pub builder: bool,
  pub version_req: Option<String>,
}

// known plugins with particular cases
pub fn known_plugins() -> HashMap<&'static str, PluginMetadata> {
  let mut plugins: HashMap<&'static str, PluginMetadata> = HashMap::new();

  // desktop-only
  for p in [
    "authenticator",
    "autostart",
    "cli",
    "global-shortcut",
    "positioner",
    "single-instance",
    "updater",
    "window-state",
  ] {
    plugins.entry(p).or_default().desktop_only = true;
  }

  // mobile-only
  for p in ["barcode-scanner", "biometric", "nfc", "haptics"] {
    plugins.entry(p).or_default().mobile_only = true;
  }

  // uses builder pattern
  for p in [
    "autostart",
    "global-shortcut",
    "localhost",
    "log",
    "sql",
    "store",
    "stronghold",
    "updater",
    "window-state",
  ] {
    plugins.entry(p).or_default().builder = true;
  }

  // rust-only
  #[allow(clippy::single_element_loop)]
  for p in ["localhost", "persisted-scope", "single-instance"] {
    plugins.entry(p).or_default().rust_only = true;
  }

  // known, but no particular config
  for p in [
    "geolocation",
    "deep-link",
    "dialog",
    "fs",
    "http",
    "notification",
    "os",
    "process",
    "shell",
    "upload",
    "websocket",
    "opener",
    "clipboard-manager",
  ] {
    plugins.entry(p).or_default();
  }

  let version_req = version_req();
  for plugin in plugins.values_mut() {
    plugin.version_req.replace(version_req.clone());
  }

  plugins
}

fn version_req() -> String {
  let pre = env!("CARGO_PKG_VERSION_PRE");
  if pre.is_empty() {
    env!("CARGO_PKG_VERSION_MAJOR").to_string()
  } else {
    format!(
      "{}.0.0-{}",
      env!("CARGO_PKG_VERSION_MAJOR"),
      pre.split('.').next().unwrap()
    )
  }
}

#[cfg(test)]
mod tests {
  use super::{builtin_plugins, find_builtin_plugin};

  #[test]
  fn builtin_plugins_list_is_canonical() {
    let plugins = builtin_plugins();
    assert_eq!(plugins.len(), 10);

    let names: Vec<&str> = plugins.iter().map(|p| p.name).collect();
    assert_eq!(
      names,
      vec![
        "dialog",
        "opener",
        "single-instance",
        "window-state",
        "notification",
        "clipboard-manager",
        "global-shortcut",
        "deep-link",
        "autostart",
        "updater",
      ]
    );

    let single_instance = find_builtin_plugin("single-instance").unwrap();
    assert!(!single_instance.has_js_acl);
    assert_eq!(single_instance.default_permission, None);
    assert_eq!(single_instance.ts_import, None);
    assert_eq!(single_instance.rust_module, "tauri::single_instance");

    let clipboard = find_builtin_plugin("clipboard-manager").unwrap();
    assert!(clipboard.has_js_acl);
    assert_eq!(
      clipboard.default_permission,
      Some("core:clipboard-manager:default")
    );
    assert_eq!(clipboard.ts_import, Some("@tauri-apps/api/clipboard"));
    assert_eq!(clipboard.rust_module, "tauri::clipboard_manager");

    let window_state = find_builtin_plugin("window-state").unwrap();
    assert_eq!(window_state.ts_import, Some("@tauri-apps/api/windowState"));

    let global_shortcut = find_builtin_plugin("global-shortcut").unwrap();
    assert_eq!(
      global_shortcut.ts_import,
      Some("@tauri-apps/api/globalShortcut")
    );

    let deep_link = find_builtin_plugin("deep-link").unwrap();
    assert_eq!(deep_link.ts_import, Some("@tauri-apps/api/deepLink"));

    assert_eq!(find_builtin_plugin("fs"), None);
  }
}
