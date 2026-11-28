// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Host environment and toolchain diagnostics (`tauri doctor`) for CTauri + CEF.

use std::{
  path::{Path, PathBuf},
  process::Command,
};

use clap::Parser;
use colored::Colorize;
use serde::Serialize;

use crate::{
  Result,
  cef::{
    CachedCefDistribution, default_cache_roots, find_workspace_root, scan_cached_distributions,
  },
  error::bail,
  helpers::cross_command,
  runtime::cef::cef_path_env,
};

/// CLI options for `tauri doctor`.
#[derive(Debug, Parser)]
#[clap(about = "Check host environment and toolchain prerequisites for CTauri + CEF")]
pub struct Options {
  /// Output diagnostics as structured JSON.
  #[clap(long)]
  pub json: bool,
}

/// Severity status of a diagnostic check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
  Ok,
  Warn,
  Error,
}

/// Result of a single prerequisite or environment check.
#[derive(Debug, Clone, Serialize)]
pub struct CheckItem {
  pub name: String,
  pub category: String,
  pub status: CheckStatus,
  pub critical: bool,
  pub available: bool,
  pub detail: Option<String>,
  pub hint: Option<String>,
}

/// Aggregated environment diagnostics report produced by `tauri doctor`.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
  pub os: &'static str,
  pub arch: &'static str,
  pub workspace_dir: Option<PathBuf>,
  pub env_cef_path: Option<PathBuf>,
  pub effective_cef_path: PathBuf,
  pub checks: Vec<CheckItem>,
  pub cef_distributions: Vec<CachedCefDistribution>,
  pub critical_missing: Vec<String>,
  pub ready: bool,
}

/// Executes `tauri doctor`.
pub fn command(options: Options) -> Result<()> {
  let workspace_dir = find_workspace_root();
  let env_cef_path = std::env::var_os("CEF_PATH").map(PathBuf::from);
  let effective_cef_path = cef_path_env();
  let cache_roots = default_cache_roots();

  let cef_distributions = scan_cached_distributions(&cache_roots, workspace_dir.as_deref());
  let mut checks = collect_common_checks(&env_cef_path, &effective_cef_path, &cef_distributions);
  checks.extend(collect_platform_checks());

  let report = aggregate_report(
    std::env::consts::OS,
    std::env::consts::ARCH,
    workspace_dir,
    env_cef_path,
    effective_cef_path,
    checks,
    cef_distributions,
  );

  if options.json {
    let json = serde_json::to_string_pretty(&report)
      .map_err(|e| crate::Error::GenericError(format!("failed to serialize doctor report: {e}")))?;
    println!("{json}");
  } else {
    print_human_report(&report);
  }

  if !report.critical_missing.is_empty() {
    bail!(
      "Missing critical prerequisite(s): {}",
      report.critical_missing.join(", ")
    );
  }

  Ok(())
}

/// Aggregates check results into a [`DoctorReport`].
pub(crate) fn aggregate_report(
  os: &'static str,
  arch: &'static str,
  workspace_dir: Option<PathBuf>,
  env_cef_path: Option<PathBuf>,
  effective_cef_path: PathBuf,
  checks: Vec<CheckItem>,
  cef_distributions: Vec<CachedCefDistribution>,
) -> DoctorReport {
  let critical_missing: Vec<String> = checks
    .iter()
    .filter(|c| c.critical && c.status == CheckStatus::Error)
    .map(|c| c.name.clone())
    .collect();
  let ready = critical_missing.is_empty() && cef_distributions.iter().any(|d| d.valid);

  DoctorReport {
    os,
    arch,
    workspace_dir,
    env_cef_path,
    effective_cef_path,
    checks,
    cef_distributions,
    critical_missing,
    ready,
  }
}

fn collect_common_checks(
  env_cef_path: &Option<PathBuf>,
  effective_cef_path: &Path,
  cef_distributions: &[CachedCefDistribution],
) -> Vec<CheckItem> {
  let mut checks = vec![
    check_command(
      "cmake",
      "common",
      "cmake",
      &["--version"],
      true,
      "Install CMake (required to build libcef_dll_wrapper)",
    ),
    check_command(
      "ninja",
      "common",
      "ninja",
      &["--version"],
      true,
      "Install Ninja (required by cef-dll-sys CMake generator)",
    ),
    check_cargo_nextest(),
    check_pnpm(),
  ];

  let valid_count = cef_distributions.iter().filter(|d| d.valid).count();
  let env_label = env_cef_path
    .as_ref()
    .map(|p| format!("CEF_PATH={}", p.display()))
    .unwrap_or_else(|| format!("CEF_PATH unset (default: {})", effective_cef_path.display()));

  if valid_count > 0 {
    let first = cef_distributions.iter().find(|d| d.valid).unwrap();
    checks.push(CheckItem {
      name: "cef-distribution".to_string(),
      category: "cef".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: Some(format!(
        "{env_label}; {valid_count} cached distribution(s), e.g. {} ({})",
        first.path.display(),
        first.size_human
      )),
      hint: None,
    });
  } else {
    checks.push(CheckItem {
      name: "cef-distribution".to_string(),
      category: "cef".to_string(),
      status: CheckStatus::Warn,
      critical: false,
      available: false,
      detail: Some(format!("{env_label}; no cached CEF distribution found")),
      hint: Some("Run `cargo tauri cef fetch` or `cargo build` to download CEF".to_string()),
    });
  }

  checks
}

fn collect_platform_checks() -> Vec<CheckItem> {
  #[allow(unused_mut)]
  let mut checks = Vec::new();

  #[cfg(target_os = "macos")]
  {
    checks.push(check_macos_system_tool(
      "plutil",
      "/usr/bin/plutil",
      &["-help"],
      true,
      "Install macOS Xcode Command Line Tools (`xcode-select --install`)",
    ));
    checks.push(check_macos_system_tool(
      "codesign",
      "/usr/bin/codesign",
      &[],
      true,
      "Install macOS Xcode Command Line Tools (`xcode-select --install`)",
    ));
    checks.push(check_xcode_clt());
  }

  #[cfg(windows)]
  {
    checks.push(check_windows_msvc());
    checks.push(check_windows_optional_tool(
      "makensis",
      &["/VERSION"],
      "Install NSIS if building NSIS installers",
    ));
    checks.push(check_windows_wix());
  }

  checks
}

fn check_command(
  name: &str,
  category: &str,
  bin: &str,
  args: &[&str],
  critical: bool,
  hint: &str,
) -> CheckItem {
  match Command::new(bin).args(args).output() {
    Ok(output) if output.status.success() => CheckItem {
      name: name.to_string(),
      category: category.to_string(),
      status: CheckStatus::Ok,
      critical,
      available: true,
      detail: first_non_empty_line(&output.stdout)
        .or_else(|| first_non_empty_line(&output.stderr))
        .or_else(|| Some("available".to_string())),
      hint: None,
    },
    Ok(output) => CheckItem {
      name: name.to_string(),
      category: category.to_string(),
      status: if critical {
        CheckStatus::Error
      } else {
        CheckStatus::Warn
      },
      critical,
      available: false,
      detail: Some(format!("exited with status {}", output.status)),
      hint: Some(hint.to_string()),
    },
    Err(err) => CheckItem {
      name: name.to_string(),
      category: category.to_string(),
      status: if critical {
        CheckStatus::Error
      } else {
        CheckStatus::Warn
      },
      critical,
      available: false,
      detail: Some(format!("not found ({err})")),
      hint: Some(hint.to_string()),
    },
  }
}

fn check_cargo_nextest() -> CheckItem {
  match Command::new("cargo").args(["nextest", "--version"]).output() {
    Ok(output) if output.status.success() => CheckItem {
      name: "cargo-nextest".to_string(),
      category: "common".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: first_non_empty_line(&output.stdout),
      hint: None,
    },
    _ => check_command(
      "cargo-nextest",
      "common",
      "cargo-nextest",
      &["--version"],
      false,
      "Install with `cargo install cargo-nextest --locked`",
    ),
  }
}

fn check_pnpm() -> CheckItem {
  match cross_command("pnpm").arg("--version").output() {
    Ok(output) if output.status.success() => CheckItem {
      name: "pnpm".to_string(),
      category: "common".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: first_non_empty_line(&output.stdout),
      hint: None,
    },
    Ok(output) => CheckItem {
      name: "pnpm".to_string(),
      category: "common".to_string(),
      status: CheckStatus::Warn,
      critical: false,
      available: false,
      detail: Some(format!("exited with status {}", output.status)),
      hint: Some("Install pnpm (`corepack enable` or `npm install -g pnpm`)".to_string()),
    },
    Err(err) => CheckItem {
      name: "pnpm".to_string(),
      category: "common".to_string(),
      status: CheckStatus::Warn,
      critical: false,
      available: false,
      detail: Some(format!("not found ({err})")),
      hint: Some("Install pnpm (`corepack enable` or `npm install -g pnpm`)".to_string()),
    },
  }
}

#[cfg(target_os = "macos")]
fn check_macos_system_tool(
  name: &str,
  default_path: &str,
  probe_args: &[&str],
  critical: bool,
  hint: &str,
) -> CheckItem {
  let resolved = if Path::new(default_path).is_file() {
    Some(PathBuf::from(default_path))
  } else {
    which::which(name).ok()
  };

  let Some(bin_path) = resolved else {
    return CheckItem {
      name: name.to_string(),
      category: "macos".to_string(),
      status: if critical {
        CheckStatus::Error
      } else {
        CheckStatus::Warn
      },
      critical,
      available: false,
      detail: Some("not found".to_string()),
      hint: Some(hint.to_string()),
    };
  };

  let detail = if probe_args.is_empty() {
    bin_path.display().to_string()
  } else {
    match Command::new(&bin_path).args(probe_args).output() {
      Ok(out) => first_non_empty_line(&out.stdout)
        .or_else(|| first_non_empty_line(&out.stderr))
        .map(|line| format!("{} ({line})", bin_path.display()))
        .unwrap_or_else(|| bin_path.display().to_string()),
      Err(_) => bin_path.display().to_string(),
    }
  };

  CheckItem {
    name: name.to_string(),
    category: "macos".to_string(),
    status: CheckStatus::Ok,
    critical,
    available: true,
    detail: Some(detail),
    hint: None,
  }
}

#[cfg(target_os = "macos")]
fn check_xcode_clt() -> CheckItem {
  match Command::new("xcode-select").arg("-p").output() {
    Ok(output) if output.status.success() => CheckItem {
      name: "xcode-select".to_string(),
      category: "macos".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: first_non_empty_line(&output.stdout),
      hint: None,
    },
    _ => CheckItem {
      name: "xcode-select".to_string(),
      category: "macos".to_string(),
      status: CheckStatus::Warn,
      critical: false,
      available: false,
      detail: Some("Xcode Command Line Tools not configured".to_string()),
      hint: Some("Run `xcode-select --install`".to_string()),
    },
  }
}

#[cfg(windows)]
fn check_windows_msvc() -> CheckItem {
  if let Ok(cl_path) = which::which("cl") {
    return CheckItem {
      name: "msvc".to_string(),
      category: "windows".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: Some(format!("cl.exe at {}", cl_path.display())),
      hint: None,
    };
  }
  if let Ok(msbuild_path) = which::which("msbuild") {
    return CheckItem {
      name: "msvc".to_string(),
      category: "windows".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: Some(format!("msbuild at {}", msbuild_path.display())),
      hint: None,
    };
  }
  if let Ok(vswhere) = tauri_bundler::bundle::vswhere_path()
    && let Ok(output) = Command::new(&*vswhere)
      .args([
        "-prerelease",
        "-products",
        "*",
        "-requires",
        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "-property",
        "displayName",
      ])
      .output()
    && output.status.success()
    && let Some(name) = first_non_empty_line(&output.stdout)
  {
    return CheckItem {
      name: "msvc".to_string(),
      category: "windows".to_string(),
      status: CheckStatus::Ok,
      critical: false,
      available: true,
      detail: Some(name),
      hint: None,
    };
  }

  CheckItem {
    name: "msvc".to_string(),
    category: "windows".to_string(),
    status: CheckStatus::Warn,
    critical: false,
    available: false,
    detail: Some("MSVC build tools (cl.exe / msbuild) not detected".to_string()),
    hint: Some("Install Visual Studio C++ Build Tools".to_string()),
  }
}

#[cfg(windows)]
fn check_windows_optional_tool(name: &str, args: &[&str], hint: &str) -> CheckItem {
  match which::which(name) {
    Ok(path) => {
      let detail = Command::new(&path)
        .args(args)
        .output()
        .ok()
        .and_then(|o| first_non_empty_line(&o.stdout))
        .map(|v| format!("{v} ({})", path.display()))
        .unwrap_or_else(|| path.display().to_string());
      CheckItem {
        name: name.to_string(),
        category: "windows".to_string(),
        status: CheckStatus::Ok,
        critical: false,
        available: true,
        detail: Some(detail),
        hint: None,
      }
    }
    Err(_) => CheckItem {
      name: name.to_string(),
      category: "windows".to_string(),
      status: CheckStatus::Warn,
      critical: false,
      available: false,
      detail: Some("not found".to_string()),
      hint: Some(hint.to_string()),
    },
  }
}

#[cfg(windows)]
fn check_windows_wix() -> CheckItem {
  for bin in ["wix", "candle"] {
    if let Ok(path) = which::which(bin) {
      return CheckItem {
        name: "wix".to_string(),
        category: "windows".to_string(),
        status: CheckStatus::Ok,
        critical: false,
        available: true,
        detail: Some(path.display().to_string()),
        hint: None,
      };
    }
  }
  CheckItem {
    name: "wix".to_string(),
    category: "windows".to_string(),
    status: CheckStatus::Warn,
    critical: false,
    available: false,
    detail: Some("not found".to_string()),
    hint: Some("Install WiX Toolset if building MSI installers".to_string()),
  }
}

fn first_non_empty_line(bytes: &[u8]) -> Option<String> {
  String::from_utf8_lossy(bytes)
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())
    .map(ToOwned::to_owned)
}

fn print_human_report(report: &DoctorReport) {
  println!(
    "{} ({}/{})",
    "CTauri Doctor".bold(),
    report.os,
    report.arch
  );
  if let Some(ws) = &report.workspace_dir {
    println!("  Workspace: {}", ws.display());
  }
  println!(
    "  CEF_PATH:  {}",
    report
      .env_cef_path
      .as_ref()
      .map(|p| p.display().to_string())
      .unwrap_or_else(|| format!("unset (default: {})", report.effective_cef_path.display()))
  );
  println!();

  for check in &report.checks {
    let icon = match check.status {
      CheckStatus::Ok => "✔".green(),
      CheckStatus::Warn => "⚠".yellow(),
      CheckStatus::Error => "✘".red(),
    };
    let detail = check.detail.as_deref().unwrap_or("");
    println!("  {icon} {:<18} {detail}", check.name.bold());
    if let Some(hint) = &check.hint {
      println!("    hint: {}", hint.cyan());
    }
  }

  if !report.cef_distributions.is_empty() {
    println!();
    println!("{}", "Cached CEF Distributions:".bold());
    for dist in &report.cef_distributions {
      let icon = if dist.valid { "✔".green() } else { "✘".red() };
      let ver = dist.version.as_deref().unwrap_or("unknown");
      println!(
        "  {icon} {} ({ver}, {}) [{}]",
        dist.path.display(),
        dist.size_human,
        dist.source
      );
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn sample_check(name: &str, status: CheckStatus, critical: bool) -> CheckItem {
    CheckItem {
      name: name.to_string(),
      category: "common".to_string(),
      status,
      critical,
      available: status == CheckStatus::Ok,
      detail: Some("detail".to_string()),
      hint: None,
    }
  }

  #[test]
  fn aggregate_report_tracks_critical_failures_and_readiness() {
    let dist = CachedCefDistribution {
      source: "default_cache".to_string(),
      path: PathBuf::from("/tmp/cef/156.0.30/cef_macos_aarch64"),
      version: Some("156.0.30".to_string()),
      size_bytes: 4096,
      size_human: "4.0 KiB".to_string(),
      valid: true,
      clean_root: None,
    };

    let report_ok = aggregate_report(
      "macos",
      "aarch64",
      None,
      None,
      PathBuf::from("/tmp/cef"),
      vec![
        sample_check("cmake", CheckStatus::Ok, true),
        sample_check("ninja", CheckStatus::Ok, true),
        sample_check("pnpm", CheckStatus::Warn, false),
      ],
      vec![dist.clone()],
    );
    assert!(report_ok.critical_missing.is_empty());
    assert!(report_ok.ready);

    let report_missing = aggregate_report(
      "macos",
      "aarch64",
      None,
      None,
      PathBuf::from("/tmp/cef"),
      vec![
        sample_check("cmake", CheckStatus::Ok, true),
        sample_check("ninja", CheckStatus::Error, true),
        sample_check("plutil", CheckStatus::Error, true),
      ],
      vec![dist],
    );
    assert_eq!(report_missing.critical_missing, vec!["ninja", "plutil"]);
    assert!(!report_missing.ready);
  }

  #[test]
  fn doctor_report_serializes_clean_json() {
    let report = aggregate_report(
      "windows",
      "x86_64",
      Some(PathBuf::from("C:/app")),
      Some(PathBuf::from("C:/cef")),
      PathBuf::from("C:/cef"),
      vec![
        sample_check("cmake", CheckStatus::Ok, true),
        sample_check("ninja", CheckStatus::Ok, true),
      ],
      Vec::new(),
    );

    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["os"], "windows");
    assert_eq!(value["arch"], "x86_64");
    assert_eq!(value["ready"], false);
    assert_eq!(value["checks"][0]["name"], "cmake");
    assert_eq!(value["checks"][0]["status"], "ok");
    assert!(value["critical_missing"].as_array().unwrap().is_empty());
  }
}
