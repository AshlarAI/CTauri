// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
  fs,
  path::{Path, PathBuf},
  process::Command,
};

use clap::{Parser, Subcommand};
use colored::Colorize;
use serde::Serialize;

use crate::{
  Result,
  cef::{
    CachedCefDistribution, CefLockVersion, default_cache_roots, find_cargo_lock_cef_version,
    find_workspace_root, scan_cached_distributions,
  },
  error::bail,
  interface::{AppInterface, AppSettings},
  runtime::cef::cef_path_env,
};

const CEF_FRAMEWORK_NAME: &str = "Chromium Embedded Framework.framework";
const HELPER_SUFFIXES: &[&str] = &["", " (GPU)", " (Renderer)", " (Plugin)", " (Alerts)"];

#[derive(Debug, Parser)]
#[clap(about = "Inspect values used by Tauri")]
pub struct Cli {
  #[clap(subcommand)]
  command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
  /// Print the default Upgrade Code used by MSI installer derived from productName.
  WixUpgradeCode,
  /// Inspect a macOS `.app` bundle for CEF framework, helpers, Info.plist, and codesign status.
  Bundle {
    /// Path to the `.app` bundle (or its `Contents/` directory).
    path: PathBuf,
    /// Output inspection results as JSON.
    #[clap(long)]
    json: bool,
  },
  /// Inspect CEF environment configuration, locked version, and cached distributions.
  Cef {
    /// Output inspection results as JSON.
    #[clap(long)]
    json: bool,
  },
}

/// Status of one of the 5 CEF helper `.app` bundles.
#[derive(Debug, Clone, Serialize)]
pub struct HelperBundleStatus {
  pub name: String,
  pub present: bool,
  pub info_plist_present: bool,
  pub executable_present: bool,
}

/// Result of running `plutil -lint` on an `Info.plist` file.
#[derive(Debug, Clone, Serialize)]
pub struct PlistLintResult {
  pub path: String,
  pub passed: Option<bool>,
  pub detail: String,
}

/// Result of running `codesign --verify --deep --strict` on the `.app` bundle.
#[derive(Debug, Clone, Serialize)]
pub struct CodesignStatus {
  pub checked: bool,
  pub valid: Option<bool>,
  pub detail: String,
}

/// Report returned by `tauri inspect bundle`.
#[derive(Debug, Clone, Serialize)]
pub struct BundleInspectionReport {
  pub bundle_path: String,
  pub valid: bool,
  pub main_binary_name: Option<String>,
  pub info_plist_present: bool,
  pub main_binary_present: bool,
  pub cef_framework_present: bool,
  pub helpers: Vec<HelperBundleStatus>,
  pub plist_lints: Vec<PlistLintResult>,
  pub codesign: CodesignStatus,
  pub issues: Vec<String>,
}

/// Report returned by `tauri inspect cef`.
#[derive(Debug, Clone, Serialize)]
pub struct CefInspectionReport {
  pub env_cef_path: Option<PathBuf>,
  pub effective_cef_path: PathBuf,
  pub workspace_dir: Option<PathBuf>,
  pub lock_version: Option<CefLockVersion>,
  pub cached_distributions: Vec<CachedCefDistribution>,
  pub total_cache_bytes: u64,
}

pub fn command(cli: Cli) -> Result<()> {
  match cli.command {
    Commands::WixUpgradeCode => {
      let dirs = crate::helpers::app_paths::resolve_dirs();
      wix_upgrade_code(dirs.tauri)
    }
    Commands::Bundle { path, json } => inspect_bundle_cmd(&path, json),
    Commands::Cef { json } => inspect_cef_cmd(json),
  }
}

// NOTE: if this is ever changed, make sure to also update Wix upgrade code generation in tauri-bundler
fn wix_upgrade_code(tauri_dir: &Path) -> Result<()> {
  let target = tauri_utils::platform::Target::Windows;
  let config = crate::helpers::config::get_config(target, &[], tauri_dir)?;

  let interface = AppInterface::new(&config, None, tauri_dir)?;

  let product_name = interface.app_settings().get_package_settings().product_name;

  let upgrade_code = uuid::Uuid::new_v5(
    &uuid::Uuid::NAMESPACE_DNS,
    format!("{product_name}.exe.app.x64").as_bytes(),
  );

  log::info!("Default WiX Upgrade Code, derived from {product_name}: {upgrade_code}");
  if let Some(code) = config
    .bundle
    .windows
    .wix
    .as_ref()
    .and_then(|wix| wix.upgrade_code)
  {
    log::info!("Application Upgrade Code override: {code}");
  }

  Ok(())
}

fn inspect_bundle_cmd(path: &Path, json: bool) -> Result<()> {
  let report = inspect_bundle(path);
  if json {
    let serialized = serde_json::to_string_pretty(&report)
      .map_err(|e| crate::Error::GenericError(format!("failed to serialize bundle report: {e}")))?;
    println!("{serialized}");
  } else {
    print_bundle_report(&report);
  }

  if !report.valid {
    bail!(
      "Bundle inspection failed with {} issue(s): {}",
      report.issues.len(),
      report.issues.join("; ")
    );
  }

  Ok(())
}

fn inspect_cef_cmd(json: bool) -> Result<()> {
  let workspace_dir = find_workspace_root();
  let env_cef_path = std::env::var_os("CEF_PATH").map(PathBuf::from);
  let effective_cef_path = cef_path_env();
  let lock_version = find_cargo_lock_cef_version(workspace_dir.as_deref());
  let cache_roots = default_cache_roots();
  let cached_distributions = scan_cached_distributions(&cache_roots, workspace_dir.as_deref());
  let total_cache_bytes = cached_distributions.iter().map(|d| d.size_bytes).sum();

  let report = CefInspectionReport {
    env_cef_path,
    effective_cef_path,
    workspace_dir,
    lock_version,
    cached_distributions,
    total_cache_bytes,
  };

  if json {
    let serialized = serde_json::to_string_pretty(&report)
      .map_err(|e| crate::Error::GenericError(format!("failed to serialize CEF report: {e}")))?;
    println!("{serialized}");
  } else {
    print_cef_report(&report);
  }

  Ok(())
}

/// Inspects a macOS `.app` bundle for CEF framework, all 5 helper apps, `Info.plist` lint,
/// and `codesign` status.
pub fn inspect_bundle(bundle_path: &Path) -> BundleInspectionReport {
  let mut issues = Vec::new();
  let app_root = normalize_app_bundle_root(bundle_path);
  let contents_dir = app_root.join("Contents");

  if !app_root.is_dir() || !contents_dir.is_dir() {
    issues.push(format!(
      "Bundle directory missing Contents/: {}",
      app_root.display()
    ));
    return BundleInspectionReport {
      bundle_path: app_root.display().to_string(),
      valid: false,
      main_binary_name: None,
      info_plist_present: false,
      main_binary_present: false,
      cef_framework_present: false,
      helpers: Vec::new(),
      plist_lints: Vec::new(),
      codesign: CodesignStatus {
        checked: false,
        valid: None,
        detail: "Bundle Contents/ directory not found".to_string(),
      },
      issues,
    };
  }

  let info_plist_path = contents_dir.join("Info.plist");
  let info_plist_present = info_plist_path.is_file();
  if !info_plist_present {
    issues.push(format!("Missing {}", info_plist_path.display()));
  }

  let macos_dir = contents_dir.join("MacOS");
  let main_binary_name = resolve_main_binary_name(&info_plist_path, &macos_dir);
  let main_binary_present = main_binary_name
    .as_ref()
    .is_some_and(|name| macos_dir.join(name).is_file());
  if !main_binary_present {
    issues.push(format!("Missing main binary in {}", macos_dir.display()));
  }

  let frameworks_dir = contents_dir.join("Frameworks");
  let framework_dir = frameworks_dir.join(CEF_FRAMEWORK_NAME);
  let cef_framework_present = framework_dir.is_dir();
  if !cef_framework_present {
    issues.push(format!("Missing {}", framework_dir.display()));
  }

  let mut plist_paths_to_lint = Vec::new();
  if info_plist_present {
    plist_paths_to_lint.push(info_plist_path);
  }
  let framework_plist = framework_dir.join("Resources").join("Info.plist");
  if framework_plist.is_file() {
    plist_paths_to_lint.push(framework_plist);
  }

  let mut helpers = Vec::new();
  if let Some(bin_name) = &main_binary_name {
    for suffix in HELPER_SUFFIXES {
      let helper_base = format!("{bin_name} Helper{suffix}");
      let helper_bundle_name = format!("{helper_base}.app");
      let helper_dir = frameworks_dir.join(&helper_bundle_name);
      let present = helper_dir.is_dir();
      let helper_plist = helper_dir.join("Contents").join("Info.plist");
      let info_plist_ok = helper_plist.is_file();
      let executable_present = helper_dir
        .join("Contents")
        .join("MacOS")
        .join(&helper_base)
        .is_file();

      if !present {
        issues.push(format!("Missing CEF helper bundle: {}", helper_dir.display()));
      } else if !info_plist_ok {
        issues.push(format!(
          "Missing Info.plist in helper bundle: {}",
          helper_plist.display()
        ));
      } else {
        plist_paths_to_lint.push(helper_plist);
      }

      helpers.push(HelperBundleStatus {
        name: helper_bundle_name,
        present,
        info_plist_present: info_plist_ok,
        executable_present,
      });
    }
  } else {
    issues.push(
      "Cannot check CEF Helper*.app bundles without a resolved main binary name".to_string(),
    );
  }

  let mut plist_lints = Vec::new();
  for plist_path in &plist_paths_to_lint {
    let lint = lint_plist(plist_path);
    if lint.passed == Some(false) {
      issues.push(format!(
        "plutil -lint failed on {}: {}",
        lint.path, lint.detail
      ));
    }
    plist_lints.push(lint);
  }

  let codesign = verify_codesign(&app_root);

  let valid = info_plist_present
    && main_binary_present
    && cef_framework_present
    && helpers.len() == HELPER_SUFFIXES.len()
    && helpers.iter().all(|h| h.present && h.info_plist_present)
    && plist_lints.iter().all(|p| p.passed != Some(false))
    && issues.is_empty();

  BundleInspectionReport {
    bundle_path: app_root.display().to_string(),
    valid,
    main_binary_name,
    info_plist_present,
    main_binary_present,
    cef_framework_present,
    helpers,
    plist_lints,
    codesign,
    issues,
  }
}

fn normalize_app_bundle_root(path: &Path) -> PathBuf {
  if path.file_name().and_then(|n| n.to_str()) == Some("Contents")
    && let Some(parent) = path.parent()
  {
    return parent.to_path_buf();
  }
  path.to_path_buf()
}

fn resolve_main_binary_name(info_plist: &Path, macos_dir: &Path) -> Option<String> {
  #[cfg(target_os = "macos")]
  if let Ok(plist::Value::Dictionary(dict)) = plist::Value::from_file(info_plist)
    && let Some(exe) = dict
      .get("CFBundleExecutable")
      .and_then(|v| v.as_string())
      .map(str::trim)
      .filter(|s| !s.is_empty())
  {
    return Some(exe.to_string());
  }

  if let Ok(xml) = fs::read_to_string(info_plist)
    && let Some(exe) = extract_plist_string_key(&xml, "CFBundleExecutable")
  {
    return Some(exe);
  }

  if let Ok(entries) = fs::read_dir(macos_dir) {
    let mut files: Vec<String> = entries
      .flatten()
      .filter(|e| e.path().is_file())
      .filter_map(|e| e.file_name().into_string().ok())
      .collect();
    files.sort();
    if let Some(first) = files.into_iter().next() {
      return Some(first);
    }
  }

  None
}

fn extract_plist_string_key(xml: &str, key: &str) -> Option<String> {
  let needle = format!("<key>{key}</key>");
  let idx = xml.find(&needle)?;
  let rest = &xml[idx + needle.len()..];
  let start_tag = "<string>";
  let end_tag = "</string>";
  let start = rest.find(start_tag)? + start_tag.len();
  let after_start = &rest[start..];
  let end = after_start.find(end_tag)?;
  let value = after_start[..end].trim();
  if value.is_empty() {
    None
  } else {
    Some(value.to_string())
  }
}

fn lint_plist(path: &Path) -> PlistLintResult {
  #[cfg(target_os = "macos")]
  {
    let bin = if Path::new("/usr/bin/plutil").is_file() {
      "/usr/bin/plutil"
    } else {
      "plutil"
    };
    match Command::new(bin).args(["-lint"]).arg(path).output() {
      Ok(output) if output.status.success() => PlistLintResult {
        path: path.display().to_string(),
        passed: Some(true),
        detail: first_non_empty_line(&output.stdout).unwrap_or_else(|| "OK".to_string()),
      },
      Ok(output) => PlistLintResult {
        path: path.display().to_string(),
        passed: Some(false),
        detail: first_non_empty_line(&output.stderr)
          .or_else(|| first_non_empty_line(&output.stdout))
          .unwrap_or_else(|| format!("exited with status {}", output.status)),
      },
      Err(err) => PlistLintResult {
        path: path.display().to_string(),
        passed: Some(false),
        detail: format!("failed to execute plutil: {err}"),
      },
    }
  }
  #[cfg(not(target_os = "macos"))]
  {
    PlistLintResult {
      path: path.display().to_string(),
      passed: None,
      detail: "plutil lint skipped (not running on macOS)".to_string(),
    }
  }
}

fn verify_codesign(app_root: &Path) -> CodesignStatus {
  #[cfg(target_os = "macos")]
  {
    let bin = if Path::new("/usr/bin/codesign").is_file() {
      "/usr/bin/codesign"
    } else {
      "codesign"
    };
    match Command::new(bin)
      .args(["--verify", "--deep", "--strict"])
      .arg(app_root)
      .output()
    {
      Ok(output) if output.status.success() => CodesignStatus {
        checked: true,
        valid: Some(true),
        detail: first_non_empty_line(&output.stderr)
          .or_else(|| first_non_empty_line(&output.stdout))
          .unwrap_or_else(|| "valid on disk".to_string()),
      },
      Ok(output) => CodesignStatus {
        checked: true,
        valid: Some(false),
        detail: first_non_empty_line(&output.stderr)
          .or_else(|| first_non_empty_line(&output.stdout))
          .unwrap_or_else(|| format!("codesign exited with status {}", output.status)),
      },
      Err(err) => CodesignStatus {
        checked: false,
        valid: None,
        detail: format!("failed to invoke codesign: {err}"),
      },
    }
  }
  #[cfg(not(target_os = "macos"))]
  {
    let _ = app_root;
    CodesignStatus {
      checked: false,
      valid: None,
      detail: "codesign verification skipped (not running on macOS)".to_string(),
    }
  }
}

fn first_non_empty_line(bytes: &[u8]) -> Option<String> {
  String::from_utf8_lossy(bytes)
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .map(ToOwned::to_owned)
}

fn print_bundle_report(report: &BundleInspectionReport) {
  println!("{} {}", "Bundle:".bold(), report.bundle_path);
  let mark = |ok: bool| if ok { "✔".green() } else { "✘".red() };

  println!("  {} Contents/Info.plist", mark(report.info_plist_present));
  println!(
    "  {} Contents/MacOS/{}",
    mark(report.main_binary_present),
    report.main_binary_name.as_deref().unwrap_or("<unknown>")
  );
  println!(
    "  {} Contents/Frameworks/{CEF_FRAMEWORK_NAME}",
    mark(report.cef_framework_present)
  );

  for helper in &report.helpers {
    let ok = helper.present && helper.info_plist_present;
    let exec_note = if helper.present && !helper.executable_present {
      " (missing helper executable)"
    } else {
      ""
    };
    println!("  {} {}{exec_note}", mark(ok), helper.name);
  }

  for lint in &report.plist_lints {
    let icon = match lint.passed {
      Some(true) => "✔".green(),
      Some(false) => "✘".red(),
      None => "-".cyan(),
    };
    println!("  {icon} plutil: {} ({})", lint.path, lint.detail);
  }

  let codesign_icon = match report.codesign.valid {
    Some(true) => "✔".green(),
    Some(false) => "⚠".yellow(),
    None => "-".cyan(),
  };
  println!("  {codesign_icon} codesign: {}", report.codesign.detail);

  if !report.issues.is_empty() {
    println!();
    println!("{}", "Issues:".red().bold());
    for issue in &report.issues {
      println!("  ✘ {issue}");
    }
  }
}

fn print_cef_report(report: &CefInspectionReport) {
  println!("{}", "CEF Environment".bold());
  println!(
    "  CEF_PATH:       {}",
    report
      .env_cef_path
      .as_ref()
      .map(|p| p.display().to_string())
      .unwrap_or_else(|| "unset".to_string())
  );
  println!("  Effective path: {}", report.effective_cef_path.display());
  if let Some(ws) = &report.workspace_dir {
    println!("  Workspace:      {}", ws.display());
  }
  if let Some(lock) = &report.lock_version {
    println!(
      "  Cargo.lock:     {} {} (CEF {}) [{}]",
      lock.crate_name,
      lock.crate_version,
      lock.cef_version,
      lock.cargo_lock_path.display()
    );
  } else {
    println!("  Cargo.lock:     no locked cef crate found");
  }

  println!();
  println!("{}", "Cached CEF Distributions".bold());
  if report.cached_distributions.is_empty() {
    println!("  (none found)");
  } else {
    for dist in &report.cached_distributions {
      let icon = if dist.valid { "✔".green() } else { "✘".red() };
      let ver = dist.version.as_deref().unwrap_or("unknown");
      println!(
        "  {icon} {} ({ver}, {}) [{}]",
        dist.path.display(),
        dist.size_human,
        dist.source
      );
    }
    println!(
      "  Total disk usage: {}",
      crate::cef::format_bytes(report.total_cache_bytes).bold()
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  const VALID_PLIST_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>MyApp</string>
  <key>CFBundleIdentifier</key>
  <string>com.example.myapp</string>
</dict>
</plist>
"#;

  fn create_valid_app_bundle(root: &Path, omit_helper_suffix: Option<&str>, omit_framework: bool) -> PathBuf {
    let app = root.join("MyApp.app");
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let frameworks = contents.join("Frameworks");

    fs::create_dir_all(&macos).unwrap();
    fs::create_dir_all(&frameworks).unwrap();
    fs::write(contents.join("Info.plist"), VALID_PLIST_XML).unwrap();
    fs::write(macos.join("MyApp"), b"binary").unwrap();

    if !omit_framework {
      fs::create_dir_all(frameworks.join(CEF_FRAMEWORK_NAME)).unwrap();
    }

    for suffix in HELPER_SUFFIXES {
      if omit_helper_suffix == Some(*suffix) {
        continue;
      }
      let helper_base = format!("MyApp Helper{suffix}");
      let helper_contents = frameworks.join(format!("{helper_base}.app")).join("Contents");
      fs::create_dir_all(helper_contents.join("MacOS")).unwrap();
      fs::write(
        helper_contents.join("Info.plist"),
        VALID_PLIST_XML.replace("<string>MyApp</string>", &format!("<string>{helper_base}</string>")),
      )
      .unwrap();
      fs::write(helper_contents.join("MacOS").join(&helper_base), b"helper").unwrap();
    }

    app
  }

  #[test]
  fn inspect_bundle_accepts_valid_cef_app_bundle() {
    let tmp = TempDir::new().unwrap();
    let app = create_valid_app_bundle(tmp.path(), None, false);

    let report = inspect_bundle(&app);
    assert!(report.valid, "expected valid bundle, issues: {:?}", report.issues);
    assert_eq!(report.main_binary_name.as_deref(), Some("MyApp"));
    assert!(report.info_plist_present);
    assert!(report.main_binary_present);
    assert!(report.cef_framework_present);
    assert_eq!(report.helpers.len(), 5);
    assert!(report.helpers.iter().all(|h| h.present && h.info_plist_present && h.executable_present));
  }

  #[test]
  fn inspect_bundle_fails_when_helper_or_framework_is_missing() {
    let tmp = TempDir::new().unwrap();

    let missing_helper = create_valid_app_bundle(&tmp.path().join("h"), Some(" (Renderer)"), false);
    let helper_report = inspect_bundle(&missing_helper);
    assert!(!helper_report.valid);
    assert!(
      helper_report
        .issues
        .iter()
        .any(|i| i.contains("MyApp Helper (Renderer).app"))
    );

    let missing_fw = create_valid_app_bundle(&tmp.path().join("f"), None, true);
    let fw_report = inspect_bundle(&missing_fw);
    assert!(!fw_report.valid);
    assert!(!fw_report.cef_framework_present);
    assert!(
      fw_report
        .issues
        .iter()
        .any(|i| i.contains(CEF_FRAMEWORK_NAME))
    );
  }
}
