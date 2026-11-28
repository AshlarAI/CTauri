// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use super::SectionItem;
use super::Status;
use colored::Colorize;
use std::{
  path::{Path, PathBuf},
  process::Command,
};

fn component_version(component: &str) -> Option<(String, Status)> {
  Command::new(component)
    .arg("-V")
    .output()
    .map(|o| String::from_utf8_lossy(o.stdout.as_slice()).to_string())
    .map(|v| {
      format!(
        "{component}: {}",
        v.split('\n')
          .next()
          .unwrap()
          .strip_prefix(&format!("{component} "))
          .unwrap_or_default()
      )
    })
    .map(|desc| (desc, Status::Success))
    .ok()
}

pub fn items() -> Vec<SectionItem> {
  vec![
    SectionItem::new().action(|| {
       component_version("rustc")
          .unwrap_or_else(|| {
            (
              format!(
                "rustc: {}\nMaybe you don't have rust installed! Visit {}",
                "not installed!".red(),
                "https://rustup.rs/".cyan()
              ),
              Status::Error,
            )
          }).into()
    }),
    SectionItem::new().action(|| {
        component_version("cargo")
          .unwrap_or_else(|| {
            (
              format!(
                "Cargo: {}\nMaybe you don't have rust installed! Visit {}",
                "not installed!".red(),
                "https://rustup.rs/".cyan()
              ),
              Status::Error,
            )
          }).into()
    }),
    SectionItem::new().action(|| {
        component_version("rustup")
            .unwrap_or_else(|| {
              (
                format!(
                  "rustup: {}\nIf you have rust installed some other way, we recommend uninstalling it\nthen use rustup instead. Visit {}",
                  "not installed!".red(),
                  "https://rustup.rs/".cyan()
                ),
                Status::Warning,
              )
            }).into()
    }),
    SectionItem::new().action(|| {
          Command::new("rustup")
            .args(["show", "active-toolchain"])
            .output()
            .map(|o| String::from_utf8_lossy(o.stdout.as_slice()).to_string())
            .map(|v| {
              format!(
                "Rust toolchain: {}",
                v.split('\n')
                  .next()
                  .unwrap()
              )
            })
            .map(|desc| (desc, Status::Success))
            .ok()
            .unwrap_or_else(|| {
              (
                format!(
                  "Rust toolchain: couldn't be detected!\nMaybe you don't have rustup installed? if so, Visit {}", "https://rustup.rs/".cyan()
                ),
                Status::Warning,
              )
            }).into()
    }),
    SectionItem::new().action(|| {
      let env_cef = std::env::var_os("CEF_PATH").map(PathBuf::from);
      let cache_cef = crate::runtime::cef::cef_path_env();
      cef_path_status(env_cef.as_deref(), &cache_cef).into()
    }),
  ]
}

pub(crate) fn cef_path_status(
  env_cef_path: Option<&Path>,
  default_cache_path: &Path,
) -> (String, Status) {
  if let Some(path) = env_cef_path {
    if path.exists() {
      (format!("CEF_PATH: {} (env)", path.display()), Status::Success)
    } else {
      (
        format!("CEF_PATH: {} (env, path does not exist)", path.display()),
        Status::Warning,
      )
    }
  } else if default_cache_path.exists() {
    (
      format!(
        "CEF_PATH: unset (cached at {})",
        default_cache_path.display()
      ),
      Status::Success,
    )
  } else {
    (
      format!(
        "CEF_PATH: unset (default cache: {})",
        default_cache_path.display()
      ),
      Status::Neutral,
    )
  }
}

#[cfg(test)]
mod tests {
  use super::cef_path_status;
  use crate::info::Status;

  #[test]
  fn reports_cef_path_env_and_cached_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("cef");
    std::fs::create_dir_all(&existing).unwrap();
    let missing = dir.path().join("missing-cef");

    let (desc, status) = cef_path_status(Some(&existing), &missing);
    assert_eq!(status, Status::Success);
    assert!(desc.contains("CEF_PATH:"));
    assert!(desc.contains("(env)"));

    let (desc, status) = cef_path_status(Some(&missing), &existing);
    assert_eq!(status, Status::Warning);
    assert!(desc.contains("path does not exist"));

    let (desc, status) = cef_path_status(None, &existing);
    assert_eq!(status, Status::Success);
    assert!(desc.contains("cached at"));

    let (desc, status) = cef_path_status(None, &missing);
    assert_eq!(status, Status::Neutral);
    assert!(desc.contains("default cache:"));
  }
}
