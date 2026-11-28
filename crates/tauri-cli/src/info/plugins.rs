// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
  collections::{HashMap, HashSet},
  fs, iter,
  path::{Path, PathBuf},
};

use crate::{
  Error,
  helpers::{
    self,
    cargo_manifest::{cargo_manifest_and_lock, crate_version},
    npm::PackageManager,
    plugins::{builtin_plugins, find_builtin_plugin},
  },
  interface::rust::get_workspace_dir,
};

use super::{SectionItem, Status, packages_nodejs, packages_rust};

#[derive(Debug)]
pub struct InstalledPackage {
  pub crate_name: String,
  pub npm_name: String,
  pub crate_version: semver::Version,
  pub npm_version: semver::Version,
}

#[derive(Debug)]
pub struct InstalledPackages(Vec<InstalledPackage>);

impl InstalledPackages {
  pub fn mismatched(&self) -> Vec<&InstalledPackage> {
    self
      .0
      .iter()
      .filter(|p| {
        p.crate_version.major != p.npm_version.major || p.crate_version.minor != p.npm_version.minor
      })
      .collect()
  }
}

pub fn installed_tauri_packages(
  frontend_dir: &Path,
  tauri_dir: &Path,
  package_manager: PackageManager,
) -> InstalledPackages {
  let known_plugins = helpers::plugins::known_plugins();
  let crate_names: Vec<String> = iter::once("tauri".to_owned())
    .chain(
      known_plugins
        .keys()
        .map(|plugin_name| format!("tauri-plugin-{plugin_name}")),
    )
    .collect();
  let npm_names: Vec<String> = iter::once("@tauri-apps/api".to_owned())
    .chain(
      known_plugins
        .keys()
        .map(|plugin_name| format!("@tauri-apps/plugin-{plugin_name}")),
    )
    .collect();

  let (manifest, lock) = cargo_manifest_and_lock(tauri_dir);

  let mut rust_plugins: HashMap<String, semver::Version> = crate_names
    .iter()
    .filter_map(|crate_name| {
      let crate_version =
        crate_version(tauri_dir, manifest.as_ref(), lock.as_ref(), crate_name).version?;
      let crate_version = semver::Version::parse(&crate_version)
        .inspect_err(|_| {
          // On first run there's no lockfile yet so we get the version requirement from Cargo.toml.
          // In our templates that's `2` which is not a valid semver version but a version requirement.
          // log::error confused users so we use log::debug to still be able to see this error if needed.
          log::debug!("Failed to parse version `{crate_version}` for crate `{crate_name}`");
        })
        .ok()?;
      Some((crate_name.clone(), crate_version))
    })
    .collect();

  let mut npm_plugins = package_manager
    .current_package_versions(&npm_names, frontend_dir)
    .unwrap_or_default();

  let installed_plugins = crate_names
    .iter()
    .zip(npm_names.iter())
    .filter_map(|(crate_name, npm_name)| {
      let (crate_name, crate_version) = rust_plugins.remove_entry(crate_name)?;
      let (npm_name, npm_version) = npm_plugins.remove_entry(npm_name)?;
      Some(InstalledPackage {
        npm_name,
        npm_version,
        crate_name,
        crate_version,
      })
    })
    .collect();

  InstalledPackages(installed_plugins)
}

pub fn items(
  frontend_dir: Option<&PathBuf>,
  tauri_dir: Option<&Path>,
  package_manager: PackageManager,
) -> Vec<SectionItem> {
  let mut items = Vec::new();

  if let Some(tauri_dir) = tauri_dir {
    let (manifest, lock) = cargo_manifest_and_lock(tauri_dir);

    let enabled_features = extract_ctauri_features_with_workspace(tauri_dir);
    let tauri_version = crate_version(tauri_dir, manifest.as_ref(), lock.as_ref(), "tauri").version;
    let frontend_dir_owned = frontend_dir.cloned();
    items.push(SectionItem::new().action(move || {
      let api_version = frontend_dir_owned.as_ref().and_then(|dir| {
        package_manager
          .current_package_version("@tauri-apps/api", dir)
          .ok()
          .flatten()
      });
      format_ctauri_plugins_summary(
        &enabled_features,
        api_version.as_deref(),
        tauri_version.as_deref(),
      )
      .into()
    }));

    for (name, metadata) in helpers::plugins::known_plugins() {
      let dep = format!("tauri-plugin-{name}");
      let crate_version = crate_version(tauri_dir, manifest.as_ref(), lock.as_ref(), &dep);
      if !crate_version.has_version() {
        continue;
      }
      let item = packages_rust::rust_section_item(&dep, crate_version);
      items.push(item);

      if metadata.rust_only {
        continue;
      }

      let Some(frontend_dir) = frontend_dir else {
        continue;
      };

      let package = format!("@tauri-apps/plugin-{name}");

      let item =
        packages_nodejs::nodejs_section_item(package, None, frontend_dir.clone(), package_manager);
      items.push(item);
    }
  }

  items
}

fn collect_tauri_features_from_doc(doc: &toml_edit::DocumentMut, out: &mut HashSet<String>) {
  let collect_from_deps = |deps: &dyn toml_edit::TableLike, out: &mut HashSet<String>| {
    if let Some(tauri_dep) = deps.get("tauri")
      && let Some(table) = tauri_dep.as_table_like()
      && let Some(features) = table.get("features").and_then(|f| f.as_array())
    {
      for item in features.iter() {
        if let Some(feature) = item.as_str() {
          out.insert(feature.to_string());
        }
      }
    }
  };

  if let Some(deps) = doc.get("dependencies").and_then(|d| d.as_table_like()) {
    collect_from_deps(deps, out);
  }

  if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
    for (_, target_table) in targets.iter() {
      if let Some(deps) = target_table
        .get("dependencies")
        .and_then(|d| d.as_table_like())
      {
        collect_from_deps(deps, out);
      }
    }
  }

  if let Some(features) = doc.get("features").and_then(|f| f.as_table()) {
    for (_, feature_list) in features.iter() {
      if let Some(arr) = feature_list.as_array() {
        for item in arr.iter() {
          if let Some(entry) = item.as_str()
            && let Some(tauri_feat) = entry.strip_prefix("tauri/")
          {
            out.insert(tauri_feat.to_string());
          }
        }
      }
    }
  }
}

/// Extracts enabled built-in CTauri plugin features from a `Cargo.toml` string in canonical order.
#[cfg(test)]
pub(crate) fn extract_ctauri_features(manifest_str: &str) -> Vec<&'static str> {
  let Ok(doc) = manifest_str.parse::<toml_edit::DocumentMut>() else {
    return Vec::new();
  };
  let mut raw_features = HashSet::new();
  collect_tauri_features_from_doc(&doc, &mut raw_features);

  builtin_plugins()
    .iter()
    .filter(|p| raw_features.contains(p.feature))
    .map(|p| p.feature)
    .collect()
}

fn extract_ctauri_features_with_workspace(tauri_dir: &Path) -> Vec<&'static str> {
  let manifest_path = tauri_dir.join("Cargo.toml");
  let Ok(manifest_str) = fs::read_to_string(&manifest_path) else {
    return Vec::new();
  };
  let Ok(doc) = manifest_str.parse::<toml_edit::DocumentMut>() else {
    return Vec::new();
  };

  let mut raw_features = HashSet::new();
  collect_tauri_features_from_doc(&doc, &mut raw_features);

  let uses_workspace_tauri = doc
    .get("dependencies")
    .and_then(|d| d.as_table_like())
    .and_then(|d| d.get("tauri"))
    .and_then(|t| t.as_table_like())
    .and_then(|t| t.get("workspace"))
    .and_then(|v| v.as_bool())
    .unwrap_or(false);

  if uses_workspace_tauri
    && let Ok(ws_dir) = get_workspace_dir(tauri_dir)
    && let Ok(ws_manifest_str) = fs::read_to_string(ws_dir.join("Cargo.toml"))
    && let Ok(ws_doc) = ws_manifest_str.parse::<toml_edit::DocumentMut>()
    && let Some(ws_tauri) = ws_doc
      .get("workspace")
      .and_then(|w| w.as_table_like())
      .and_then(|w| w.get("dependencies"))
      .and_then(|d| d.as_table_like())
      .and_then(|d| d.get("tauri"))
      .and_then(|t| t.as_table_like())
    && let Some(features) = ws_tauri.get("features").and_then(|f| f.as_array())
  {
    for item in features.iter() {
      if let Some(feature) = item.as_str() {
        raw_features.insert(feature.to_string());
      }
    }
  }

  builtin_plugins()
    .iter()
    .filter(|p| raw_features.contains(p.feature))
    .map(|p| p.feature)
    .collect()
}

/// Formats enabled built-in CTauri features with a consistency note against `@tauri-apps/api`.
pub(crate) fn format_ctauri_plugins_summary(
  enabled_features: &[&str],
  api_version: Option<&str>,
  tauri_version: Option<&str>,
) -> (String, Status) {
  if enabled_features.is_empty() {
    return (
      "Built-in CTauri plugins: none".to_string(),
      Status::Neutral,
    );
  }

  let features_list = enabled_features.join(", ");
  let has_js_plugins = enabled_features
    .iter()
    .any(|f| find_builtin_plugin(f).is_some_and(|p| p.has_js_acl));

  if !has_js_plugins {
    return match api_version {
      Some(ver) => {
        if let (Some(api), Some(tauri)) = (
          semver::Version::parse(ver).ok(),
          tauri_version.and_then(|tv| semver::Version::parse(tv).ok()),
        ) && (api.major != tauri.major || api.minor != tauri.minor)
        {
          return (
            format!(
              "Built-in CTauri plugins: {features_list} (Rust-only; @tauri-apps/api {ver} differs from tauri {tauri})"
            ),
            Status::Warning,
          );
        }
        (
          format!("Built-in CTauri plugins: {features_list} (Rust-only; @tauri-apps/api {ver})"),
          Status::Success,
        )
      }
      None => (
        format!("Built-in CTauri plugins: {features_list} (Rust-only)"),
        Status::Success,
      ),
    };
  }

  match api_version {
    None => (
      format!(
        "Built-in CTauri plugins: {features_list} (@tauri-apps/api not installed; install @tauri-apps/api v3 for JS bindings)"
      ),
      Status::Warning,
    ),
    Some(ver) => match semver::Version::parse(ver) {
      Ok(api) if api.major < 3 => (
        format!(
          "Built-in CTauri plugins: {features_list} (@tauri-apps/api {ver} is < v3; upgrade to @tauri-apps/api v3 for built-in plugin bindings)"
        ),
        Status::Warning,
      ),
      Ok(api) => {
        if let Some(tauri) = tauri_version.and_then(|tv| semver::Version::parse(tv).ok())
          && (api.major != tauri.major || api.minor != tauri.minor)
        {
          return (
            format!(
              "Built-in CTauri plugins: {features_list} (@tauri-apps/api {ver} vs tauri {tauri} major/minor mismatch)"
            ),
            Status::Warning,
          );
        }
        (
          format!("Built-in CTauri plugins: {features_list} (consistent with @tauri-apps/api {ver})"),
          Status::Success,
        )
      }
      Err(_) => (
        format!("Built-in CTauri plugins: {features_list} (@tauri-apps/api {ver})"),
        Status::Neutral,
      ),
    },
  }
}

pub fn check_mismatched_packages(frontend_dir: &Path, tauri_path: &Path) -> crate::Result<()> {
  let installed_packages = installed_tauri_packages(
    frontend_dir,
    tauri_path,
    PackageManager::from_project(frontend_dir),
  );
  let mismatched_packages = installed_packages.mismatched();
  if mismatched_packages.is_empty() {
    return Ok(());
  }
  let mismatched_text = mismatched_packages
    .iter()
    .map(
      |InstalledPackage {
         crate_name,
         crate_version,
         npm_name,
         npm_version,
       }| format!("{crate_name} (v{crate_version}) : {npm_name} (v{npm_version})"),
    )
    .collect::<Vec<_>>()
    .join("\n");
  Err(Error::GenericError(format!(
    "Found version mismatched Tauri packages. Make sure the NPM package and Rust crate versions are on the same major/minor releases:\n{mismatched_text}"
  )))
}

#[cfg(test)]
mod tests {
  use super::{extract_ctauri_features, format_ctauri_plugins_summary};
  use crate::info::Status;

  #[test]
  fn extracts_ctauri_features_from_manifest() {
    let manifest = r#"
[package]
name = "app"
version = "0.1.0"

[dependencies]
tauri = { version = "3.0.0-alpha.6", features = ["updater", "dialog", "tray-icon"] }

[target.'cfg(target_os = "macos")'.dependencies]
tauri = { version = "3.0.0-alpha.6", features = ["notification"] }

[features]
extra = ["tauri/opener", "tauri/dialog"]
"#;
    assert_eq!(
      extract_ctauri_features(manifest),
      vec!["dialog", "opener", "notification", "updater"]
    );
  }

  #[test]
  fn formats_ctauri_plugins_summary_with_api_consistency_note() {
    let (desc, status) = format_ctauri_plugins_summary(&[], Some("3.0.0-alpha.3"), None);
    assert_eq!(status, Status::Neutral);
    assert_eq!(desc, "Built-in CTauri plugins: none");

    let (desc, status) = format_ctauri_plugins_summary(
      &["dialog", "opener"],
      Some("3.0.0-alpha.3"),
      Some("3.0.0-alpha.6"),
    );
    assert_eq!(status, Status::Success);
    assert!(desc.contains("dialog, opener"));
    assert!(desc.contains("consistent with @tauri-apps/api 3.0.0-alpha.3"));

    let (desc, status) = format_ctauri_plugins_summary(
      &["dialog"],
      Some("2.12.4"),
      Some("3.0.0-alpha.6"),
    );
    assert_eq!(status, Status::Warning);
    assert!(desc.contains("< v3"));

    let (desc, status) =
      format_ctauri_plugins_summary(&["dialog"], None, Some("3.0.0-alpha.6"));
    assert_eq!(status, Status::Warning);
    assert!(desc.contains("not installed"));

    let (desc, status) = format_ctauri_plugins_summary(
      &["single-instance"],
      Some("3.0.0-alpha.3"),
      Some("3.0.0-alpha.6"),
    );
    assert_eq!(status, Status::Success);
    assert!(desc.contains("Rust-only"));
  }
}
