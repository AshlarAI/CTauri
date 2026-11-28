// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use super::SectionItem;
use crate::helpers::{
  cargo_manifest::{CargoLock, cargo_manifest_and_lock},
  config::ConfigMetadata,
  framework,
};
use std::{
  fs::read_to_string,
  path::{Path, PathBuf},
};

pub fn items(
  config: &ConfigMetadata,
  frontend_dir: Option<&PathBuf>,
  tauri_dir: Option<&Path>,
) -> Vec<SectionItem> {
  let mut items = Vec::new();
  if let Some(tauri_dir) = tauri_dir {
    let manifest_str = read_to_string(tauri_dir.join("Cargo.toml")).ok();
    let (_, lock) = cargo_manifest_and_lock(tauri_dir);
    let runtime = detect_runtime_name(manifest_str.as_deref(), lock.as_ref());
    items.push(SectionItem::new().description(format!("runtime: {runtime}")));

    if let Some(cef_version) = lock.as_ref().and_then(extract_cef_version) {
      items.push(SectionItem::new().description(format!("cef crate (Cargo.lock): {cef_version}")));
    }
  }

  let bundle_or_build = if config.bundle.active {
    "bundle"
  } else {
    "build"
  };
  items.push(SectionItem::new().description(format!("build-type: {bundle_or_build}")));

  let csp = config
    .app
    .security
    .csp
    .clone()
    .map(|c| c.to_string())
    .unwrap_or_else(|| "unset".to_string());
  items.push(SectionItem::new().description(format!("CSP: {csp}")));

  if let Some(frontend_dist) = &config.build.frontend_dist {
    items.push(SectionItem::new().description(format!("frontendDist: {frontend_dist}")));
  }

  if let Some(dev_url) = &config.build.dev_url {
    items.push(SectionItem::new().description(format!("devUrl: {dev_url}")));
  }

  if let Some(frontend_dir) = frontend_dir
    && let Ok(package_json) = read_to_string(frontend_dir.join("package.json"))
  {
    let (framework, bundler) = framework::infer_from_package_json(&package_json);

    if let Some(framework) = framework {
      items.push(SectionItem::new().description(format!("framework: {framework}")));
    }

    if let Some(bundler) = bundler {
      items.push(SectionItem::new().description(format!("bundler: {bundler}")));
    }
  }

  items
}

fn manifest_has_dependency(manifest: &toml_edit::DocumentMut, crate_name: &str) -> bool {
  let table_has_dep = |deps: &dyn toml_edit::TableLike| -> bool {
    let Some(dep) = deps.get(crate_name) else {
      return false;
    };
    match dep.as_table_like() {
      Some(t) => !t
        .get("optional")
        .and_then(|v| v.as_value())
        .and_then(|v| v.as_bool())
        .unwrap_or(false),
      None => true,
    }
  };

  if manifest
    .get("dependencies")
    .and_then(|d| d.as_table_like())
    .is_some_and(table_has_dep)
  {
    return true;
  }

  if let Some(targets) = manifest.get("target").and_then(|t| t.as_table()) {
    for (_, target_table) in targets.iter() {
      if target_table
        .get("dependencies")
        .and_then(|d| d.as_table_like())
        .is_some_and(table_has_dep)
      {
        return true;
      }
    }
  }

  false
}

/// Detects the active webview runtime (`CEF`, `Wry`, or `unknown`) from `Cargo.toml` and `Cargo.lock`.
pub(crate) fn detect_runtime_name(
  manifest_str: Option<&str>,
  lock: Option<&CargoLock>,
) -> &'static str {
  if let Some(manifest) = manifest_str.and_then(|s| s.parse::<toml_edit::DocumentMut>().ok()) {
    if manifest_has_dependency(&manifest, "tauri-runtime-cef") {
      return "CEF";
    }
    if manifest_has_dependency(&manifest, "tauri-runtime-wry") {
      return "Wry";
    }
  }

  if let Some(lock) = lock {
    if lock.package.iter().any(|p| p.name == "tauri-runtime-cef") {
      return "CEF";
    }
    if lock.package.iter().any(|p| p.name == "tauri-runtime-wry") {
      return "Wry";
    }
  }

  "unknown"
}

/// Extracts the `cef` crate version(s) from a parsed `Cargo.lock`.
pub(crate) fn extract_cef_version(lock: &CargoLock) -> Option<String> {
  let mut versions = Vec::new();
  for pkg in &lock.package {
    if pkg.name == "cef" && !versions.contains(&pkg.version) {
      versions.push(pkg.version.clone());
    }
  }
  if versions.is_empty() {
    None
  } else {
    Some(versions.join(", "))
  }
}

/// Parses a `Cargo.lock` string and extracts the `cef` crate version(s).
#[cfg(test)]
pub(crate) fn extract_cef_version_from_lock_str(lock_str: &str) -> Option<String> {
  let lock: CargoLock = toml::from_str(lock_str).ok()?;
  extract_cef_version(&lock)
}

#[cfg(test)]
mod tests {
  use super::{detect_runtime_name, extract_cef_version_from_lock_str};
  use crate::helpers::cargo_manifest::CargoLock;

  #[test]
  fn extracts_cef_version_from_cargo_lock() {
    let lock = r#"
version = 4

[[package]]
name = "tauri"
version = "3.0.0-alpha.6"

[[package]]
name = "cef"
version = "146.3.1+146.0.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
    assert_eq!(
      extract_cef_version_from_lock_str(lock).as_deref(),
      Some("146.3.1+146.0.10")
    );

    let lock_without_cef = r#"
version = 4

[[package]]
name = "tauri"
version = "3.0.0-alpha.6"
"#;
    assert_eq!(extract_cef_version_from_lock_str(lock_without_cef), None);
  }

  #[test]
  fn detects_cef_runtime_from_manifest_or_lock() {
    let manifest_cef = r#"
[dependencies]
tauri = "3.0.0-alpha.6"
tauri-runtime-cef = "3.0.0-alpha.7"
"#;
    assert_eq!(detect_runtime_name(Some(manifest_cef), None), "CEF");

    let manifest_wry = r#"
[dependencies]
tauri = "3.0.0-alpha.6"
tauri-runtime-wry = "3.0.0-alpha.6"
"#;
    assert_eq!(detect_runtime_name(Some(manifest_wry), None), "Wry");

    let lock_cef: CargoLock = toml::from_str(
      r#"
[[package]]
name = "tauri-runtime-cef"
version = "3.0.0-alpha.7"
"#,
    )
    .unwrap();
    assert_eq!(detect_runtime_name(None, Some(&lock_cef)), "CEF");
  }
}
