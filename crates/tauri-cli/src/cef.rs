// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Manage cached CEF (Chromium Embedded Framework) binary distributions.

use std::{
  collections::HashSet,
  fs,
  path::{Path, PathBuf},
  time::Duration,
};

use clap::{Parser, Subcommand};
use colored::Colorize;
use download_cef::OsAndArch;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::{
  Error, Result,
  helpers::{
    app_paths::resolve_tauri_dir, cargo_manifest::CargoLock, prompts,
  },
  runtime::cef::cef_path_env,
};

const CEF_FRAMEWORK_NAME: &str = "Chromium Embedded Framework.framework";

/// CLI options for `tauri cef`.
#[derive(Debug, Parser)]
#[clap(about = "Manage cached CEF binary distributions")]
pub struct Options {
  #[clap(subcommand)]
  pub command: Commands,
}

/// Subcommands for `tauri cef`.
#[derive(Debug, Subcommand)]
pub enum Commands {
  /// Download and extract the CEF binary distribution.
  #[clap(disable_version_flag = true)]
  Fetch {
    /// Expected CEF version (defaults to the `cef` crate version from Cargo.lock).
    #[clap(long)]
    version: Option<String>,
    /// Target cache or extraction directory (defaults to CEF_PATH or user cache).
    #[clap(long)]
    dir: Option<PathBuf>,
  },
  /// List and remove cached CEF binary distributions.
  Clean {
    /// Print cached distributions that would be removed without deleting files.
    #[clap(long)]
    dry_run: bool,
    /// Skip the confirmation prompt before deleting cached distributions.
    #[clap(short, long)]
    yes: bool,
    /// Keep cached distributions matching this version (or `latest`).
    #[clap(long)]
    keep: Option<String>,
  },
}

/// Resolved `cef` crate and CEF distribution version from `Cargo.lock`.
#[derive(Debug, Clone, Serialize)]
pub struct CefLockVersion {
  pub crate_name: String,
  pub crate_version: String,
  pub cef_version: String,
  pub cargo_lock_path: PathBuf,
}

/// A discovered CEF binary distribution on disk.
#[derive(Debug, Clone, Serialize)]
pub struct CachedCefDistribution {
  pub source: String,
  pub path: PathBuf,
  pub version: Option<String>,
  pub size_bytes: u64,
  pub size_human: String,
  pub valid: bool,
  #[serde(skip_serializing)]
  pub(crate) clean_root: Option<PathBuf>,
}

#[derive(Deserialize)]
struct ArchiveJsonMeta {
  name: String,
}

/// Executes `tauri cef`.
pub fn command(options: Options) -> Result<()> {
  match options.command {
    Commands::Fetch { version, dir } => fetch(version, dir),
    Commands::Clean {
      dry_run,
      yes,
      keep,
    } => clean(dry_run, yes, keep),
  }
}

/// Returns the platform marker file/directory inside an extracted CEF distribution.
pub(crate) fn cef_marker_name() -> &'static str {
  if cfg!(target_os = "macos") {
    CEF_FRAMEWORK_NAME
  } else if cfg!(target_os = "windows") {
    "libcef.dll"
  } else {
    "libcef.so"
  }
}

/// Returns `true` if `dir` contains the platform CEF binary marker.
pub(crate) fn is_valid_cef_dir(dir: &Path) -> bool {
  dir.join(cef_marker_name()).exists()
}

/// Normalizes a `cef` crate version or CEF build string into the bare CEF version
/// expected by `download_cef` (for example `156.6.0+156.0.30` -> `156.0.30`,
/// `136.1.4+gabc+chromium-136.0.0.0` -> `136.1.4`).
pub(crate) fn normalize_cef_version(raw: &str) -> String {
  let trimmed = raw.trim();
  if let Some((prefix, suffix)) = trimmed.split_once('+')
    && suffix.starts_with('g')
  {
    return prefix.to_string();
  }
  download_cef::default_version(trimmed)
}

/// Searches for `Cargo.lock` near `start_dir` (or the active Tauri/current directory)
/// and extracts the locked `cef` (or `cef-dll-sys`) version.
pub(crate) fn find_cargo_lock_cef_version(start_dir: Option<&Path>) -> Option<CefLockVersion> {
  let mut candidates = Vec::new();
  if let Some(dir) = start_dir {
    candidates.push(dir.to_path_buf());
  } else {
    if let Some(tauri_dir) = resolve_tauri_dir() {
      candidates.push(tauri_dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
      candidates.push(cwd);
    }
  }

  let mut visited = HashSet::new();
  for start in candidates {
    for ancestor in start.ancestors() {
      let lock_path = ancestor.join("Cargo.lock");
      if !visited.insert(lock_path.clone()) || !lock_path.is_file() {
        continue;
      }
      if let Some(info) = parse_cef_version_from_lock(&lock_path) {
        return Some(info);
      }
    }
  }

  None
}

pub(crate) fn parse_cef_version_from_lock(lock_path: &Path) -> Option<CefLockVersion> {
  let contents = fs::read_to_string(lock_path).ok()?;
  let lock: CargoLock = toml::from_str(&contents).ok()?;

  for crate_name in ["cef", "cef-dll-sys"] {
    let matches: Vec<_> = lock
      .package
      .iter()
      .filter(|pkg| pkg.name == crate_name)
      .collect();
    if matches.len() == 1 {
      let pkg = matches[0];
      return Some(CefLockVersion {
        crate_name: pkg.name.clone(),
        crate_version: pkg.version.clone(),
        cef_version: normalize_cef_version(&pkg.version),
        cargo_lock_path: lock_path.to_path_buf(),
      });
    }
  }

  None
}

/// Returns the default cache root directories to inspect for CEF distributions.
pub(crate) fn default_cache_roots() -> Vec<(String, PathBuf)> {
  let mut roots = Vec::new();

  if let Some(env_path) = std::env::var_os("CEF_PATH").map(PathBuf::from) {
    roots.push(("CEF_PATH".to_string(), env_path));
  }

  if let Some(cache_dir) = dirs::cache_dir() {
    roots.push(("default_cache".to_string(), cache_dir.join("tauri-cef")));
    roots.push(("user_cache".to_string(), cache_dir.join("cef")));
  }

  roots
}

/// Computes the recursive disk size in bytes of `path` without following symlinks.
pub(crate) fn dir_size(path: &Path) -> u64 {
  let Ok(meta) = fs::symlink_metadata(path) else {
    return 0;
  };
  if meta.is_file() {
    return meta.len();
  }
  if !meta.is_dir() {
    return 0;
  }

  WalkDir::new(path)
    .follow_links(false)
    .into_iter()
    .filter_map(|entry| entry.ok())
    .filter(|entry| entry.file_type().is_file())
    .filter_map(|entry| entry.metadata().ok())
    .map(|meta| meta.len())
    .sum()
}

/// Formats a byte count in human-readable units.
pub(crate) fn format_bytes(bytes: u64) -> String {
  const KIB: f64 = 1024.0;
  const MIB: f64 = KIB * 1024.0;
  const GIB: f64 = MIB * 1024.0;

  let b = bytes as f64;
  if b >= GIB {
    format!("{:.2} GiB", b / GIB)
  } else if b >= MIB {
    format!("{:.1} MiB", b / MIB)
  } else if b >= KIB {
    format!("{:.1} KiB", b / KIB)
  } else {
    format!("{bytes} B")
  }
}

fn read_archive_json_version(dir: &Path) -> Option<String> {
  let archive_path = dir.join("archive.json");
  let contents = fs::read_to_string(archive_path).ok()?;
  let meta: ArchiveJsonMeta = serde_json::from_str(&contents).ok()?;
  let trimmed = meta.name.strip_prefix("cef_binary_").unwrap_or(&meta.name);
  Some(normalize_cef_version(trimmed))
}

/// Scans `roots` (and optional `workspace_dir/target/*/build/cef-dll-sys-*/out/cef_*`)
/// for cached CEF distributions, deduplicating identical canonical paths.
pub(crate) fn scan_cached_distributions(
  roots: &[(String, PathBuf)],
  workspace_dir: Option<&Path>,
) -> Vec<CachedCefDistribution> {
  let mut out = Vec::new();
  let mut seen = HashSet::new();

  for (source, root) in roots {
    collect_from_root(source, root, &mut seen, &mut out);
  }

  if let Some(ws) = workspace_dir {
    collect_from_target(ws, &mut seen, &mut out);
  }

  out
}

fn record_distribution(
  source: &str,
  path: PathBuf,
  inferred_version: Option<String>,
  clean_root: Option<PathBuf>,
  valid: bool,
  seen: &mut HashSet<PathBuf>,
  out: &mut Vec<CachedCefDistribution>,
) {
  let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
  if !seen.insert(key) {
    return;
  }
  let version = read_archive_json_version(&path).or(inferred_version);
  let size_bytes = dir_size(&path);
  out.push(CachedCefDistribution {
    source: source.to_string(),
    path,
    version,
    size_bytes,
    size_human: format_bytes(size_bytes),
    valid,
    clean_root,
  });
}

fn collect_from_root(
  source: &str,
  root: &Path,
  seen: &mut HashSet<PathBuf>,
  out: &mut Vec<CachedCefDistribution>,
) {
  if !root.is_dir() {
    return;
  }

  if is_valid_cef_dir(root) {
    record_distribution(source, root.to_path_buf(), None, None, true, seen, out);
    return;
  }

  let Ok(entries) = fs::read_dir(root) else {
    return;
  };
  let mut subdirs: Vec<PathBuf> = entries
    .flatten()
    .map(|e| e.path())
    .filter(|p| p.is_dir())
    .collect();
  subdirs.sort();

  for ver_path in subdirs {
    let dir_name = ver_path
      .file_name()
      .and_then(|n| n.to_str())
      .map(ToOwned::to_owned);

    if is_valid_cef_dir(&ver_path) {
      record_distribution(
        source,
        ver_path.clone(),
        dir_name,
        Some(root.to_path_buf()),
        true,
        seen,
        out,
      );
      continue;
    }

    let Ok(arch_entries) = fs::read_dir(&ver_path) else {
      continue;
    };
    let mut arch_dirs: Vec<PathBuf> = arch_entries
      .flatten()
      .map(|e| e.path())
      .filter(|p| p.is_dir())
      .collect();
    arch_dirs.sort();

    for arch_path in arch_dirs {
      if is_valid_cef_dir(&arch_path) {
        record_distribution(
          source,
          arch_path,
          dir_name.clone(),
          Some(root.to_path_buf()),
          true,
          seen,
          out,
        );
      }
    }
  }
}

fn collect_from_target(
  workspace_dir: &Path,
  seen: &mut HashSet<PathBuf>,
  out: &mut Vec<CachedCefDistribution>,
) {
  let target_dir = workspace_dir.join("target");
  let Ok(profiles) = fs::read_dir(&target_dir) else {
    return;
  };

  let preferred_prefixes: &[&str] = if cfg!(target_os = "macos") {
    &["cef_macos_aarch64", "cef_macos_x86_64"]
  } else if cfg!(target_os = "windows") {
    &["cef_windows_x86_64", "cef_windows_aarch64", "cef_windows_x86"]
  } else {
    &["cef_"]
  };

  let mut profile_dirs: Vec<PathBuf> = profiles
    .flatten()
    .map(|e| e.path())
    .filter(|p| p.is_dir())
    .collect();
  profile_dirs.sort();

  for profile_dir in profile_dirs {
    let profile_name = profile_dir
      .file_name()
      .and_then(|n| n.to_str())
      .unwrap_or("unknown");
    let build_dir = profile_dir.join("build");
    let Ok(crates) = fs::read_dir(&build_dir) else {
      continue;
    };

    for entry in crates.flatten() {
      let name = entry.file_name();
      let Some(name_str) = name.to_str() else {
        continue;
      };
      if !name_str.starts_with("cef-dll-sys-") {
        continue;
      }

      let out_dir = entry.path().join("out");
      let Ok(sub_entries) = fs::read_dir(&out_dir) else {
        continue;
      };
      for sub in sub_entries.flatten() {
        let sub_path = sub.path();
        if !sub_path.is_dir() {
          continue;
        }
        let sub_name = sub.file_name();
        let Some(sub_str) = sub_name.to_str() else {
          continue;
        };
        if preferred_prefixes.iter().any(|p| sub_str.starts_with(p)) {
          let valid = is_valid_cef_dir(&sub_path);
          record_distribution(
            &format!("target/{profile_name}/build"),
            sub_path,
            None,
            None,
            valid,
            seen,
            out,
          );
        }
      }
    }
  }
}

/// Finds a workspace/project root near `current_dir` or `resolve_tauri_dir()` that contains
/// `Cargo.lock` or `target/`.
pub(crate) fn find_workspace_root() -> Option<PathBuf> {
  if let Some(tauri_dir) = resolve_tauri_dir() {
    for ancestor in tauri_dir.ancestors() {
      if ancestor.join("Cargo.lock").is_file() || ancestor.join("target").is_dir() {
        return Some(ancestor.to_path_buf());
      }
    }
    return Some(tauri_dir);
  }

  let cwd = std::env::current_dir().ok()?;
  for ancestor in cwd.ancestors() {
    if ancestor.join("Cargo.lock").is_file() || ancestor.join("target").is_dir() {
      return Some(ancestor.to_path_buf());
    }
  }
  None
}

fn fetch(version: Option<String>, dir: Option<PathBuf>) -> Result<()> {
  let resolved_version = match version {
    Some(v) => normalize_cef_version(&v),
    None => find_cargo_lock_cef_version(None)
      .map(|info| info.cef_version)
      .ok_or_else(|| {
        Error::GenericError(
          "Could not determine CEF version from Cargo.lock; pass `--version <CEF_VERSION>`."
            .to_string(),
        )
      })?,
  };

  let target = download_cef::DEFAULT_TARGET;
  let os_arch = OsAndArch::try_from(target)
    .map_err(|e| Error::GenericError(format!("unsupported CEF target `{target}`: {e}")))?;

  let base_dir = dir.unwrap_or_else(cef_path_env);

  if is_valid_cef_dir(&base_dir)
    && download_cef::check_archive_json(&resolved_version, &base_dir.to_string_lossy()).is_ok()
  {
    println!(
      "{} CEF {} is already present at {}",
      "✔".green(),
      resolved_version,
      base_dir.display()
    );
    println!("CEF_PATH={}", base_dir.display());
    return Ok(());
  }

  let version_dir = base_dir.join(&resolved_version);
  let extracted_dir = version_dir.join(os_arch.to_string());
  if is_valid_cef_dir(&extracted_dir)
    && (!extracted_dir.join("archive.json").exists()
      || download_cef::check_archive_json(&resolved_version, &extracted_dir.to_string_lossy())
        .is_ok())
  {
    println!(
      "{} CEF {} is already present at {}",
      "✔".green(),
      resolved_version,
      extracted_dir.display()
    );
    println!("CEF_PATH={}", base_dir.display());
    return Ok(());
  }

  let download_url = download_cef::default_download_url();
  println!(
    "Fetching CEF {} for {} into {}...",
    resolved_version.bold(),
    target,
    version_dir.display()
  );

  let index = download_cef::CefIndex::download_from(&download_url)
    .map_err(|e| Error::GenericError(format!("failed to download CEF index: {e}")))?;
  let platform = index
    .platform(target)
    .map_err(|e| Error::GenericError(format!("unsupported CEF platform `{target}`: {e}")))?;
  let cef_version = platform.version(&resolved_version).map_err(|e| {
    Error::GenericError(format!(
      "CEF version `{resolved_version}` not found for `{target}`: {e}"
    ))
  })?;

  let archive = cef_version
    .download_archive_with_retry_from(
      &download_url,
      &version_dir,
      true,
      Duration::from_secs(15),
      3,
    )
    .map_err(|e| Error::GenericError(format!("failed to download CEF archive: {e}")))?;

  let result_dir = download_cef::extract_target_archive(target, &archive, &version_dir, true)
    .map_err(|e| Error::GenericError(format!("failed to extract CEF archive: {e}")))?;

  cef_version
    .write_archive_json(&result_dir)
    .map_err(|e| Error::GenericError(format!("failed to write archive.json: {e}")))?;

  let _ = fs::remove_file(&archive);

  println!(
    "{} Extracted CEF {} to {}",
    "✔".green(),
    resolved_version,
    result_dir.display()
  );
  println!("CEF_PATH={}", base_dir.display());

  Ok(())
}

fn clean(dry_run: bool, yes: bool, keep: Option<String>) -> Result<()> {
  let mut roots = Vec::new();
  if let Some(env_path) = std::env::var_os("CEF_PATH").map(PathBuf::from) {
    roots.push(("CEF_PATH".to_string(), env_path));
  }
  if let Some(cache_dir) = dirs::cache_dir() {
    roots.push(("default_cache".to_string(), cache_dir.join("tauri-cef")));
    roots.push(("user_cache".to_string(), cache_dir.join("cef")));
  }

  clean_roots(&roots, dry_run, yes, keep.as_deref())
}

fn resolve_keep_version(
  entries: &[CachedCefDistribution],
  keep: Option<&str>,
) -> Option<String> {
  let keep = keep?;
  if keep.eq_ignore_ascii_case("latest") {
    return entries
      .iter()
      .filter_map(|e| e.version.as_ref())
      .max_by(|a, b| {
        match (semver::Version::parse(a), semver::Version::parse(b)) {
          (Ok(va), Ok(vb)) => va.cmp(&vb),
          _ => a.cmp(b),
        }
      })
      .cloned();
  }
  Some(normalize_cef_version(keep))
}

fn should_keep_entry(entry: &CachedCefDistribution, keep_version: Option<&str>) -> bool {
  let Some(keep) = keep_version else {
    return false;
  };
  if entry.version.as_deref() == Some(keep) {
    return true;
  }
  entry
    .path
    .components()
    .any(|c| c.as_os_str().to_str() == Some(keep))
}

pub(crate) fn clean_roots(
  roots: &[(String, PathBuf)],
  dry_run: bool,
  yes: bool,
  keep: Option<&str>,
) -> Result<()> {
  let entries = scan_cached_distributions(roots, None);
  if entries.is_empty() {
    println!("No cached CEF distributions found.");
    return Ok(());
  }

  let keep_version = resolve_keep_version(&entries, keep);
  let mut to_remove = Vec::new();
  let mut reclaimable_bytes = 0u64;

  println!("Cached CEF distributions:");
  for entry in &entries {
    let kept = should_keep_entry(entry, keep_version.as_deref());
    let tag = if kept {
      "keep".green()
    } else {
      "remove".yellow()
    };
    let ver = entry.version.as_deref().unwrap_or("unknown");
    println!(
      "  [{tag}] {} ({ver}, {}) [{}]",
      entry.path.display(),
      entry.size_human,
      entry.source
    );
    if !kept {
      reclaimable_bytes += entry.size_bytes;
      to_remove.push(entry);
    }
  }

  if to_remove.is_empty() {
    println!("Nothing to remove.");
    return Ok(());
  }

  println!(
    "Total reclaimable space: {} across {} distribution(s).",
    format_bytes(reclaimable_bytes).bold(),
    to_remove.len()
  );

  if dry_run {
    println!("Dry run: no files were removed.");
    return Ok(());
  }

  if !yes {
    let confirmed = prompts::confirm(
      &format!(
        "Remove {} cached CEF distribution(s) ({})?",
        to_remove.len(),
        format_bytes(reclaimable_bytes)
      ),
      Some(false),
    )?;
    if !confirmed {
      println!("Aborted.");
      return Ok(());
    }
  }

  let mut removed_count = 0usize;
  for entry in to_remove {
    fs::remove_dir_all(&entry.path).map_err(|error| Error::Fs {
      context: "failed to remove cached CEF distribution",
      path: entry.path.clone(),
      error,
    })?;
    removed_count += 1;

    // Prune empty version parent directory if we removed `<root>/<version>/<os_arch>`.
    if let (Some(clean_root), Some(parent)) = (&entry.clean_root, entry.path.parent())
      && parent != clean_root
      && fs::read_dir(parent)
        .map(|mut d| d.next().is_none())
        .unwrap_or(false)
    {
      let _ = fs::remove_dir(parent);
    }
  }

  println!(
    "{} Removed {removed_count} cached CEF distribution(s), freed {}.",
    "✔".green(),
    format_bytes(reclaimable_bytes)
  );
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  fn create_fake_cef_dist(dir: &Path, payload_bytes: &[u8], archive_name: Option<&str>) {
    fs::create_dir_all(dir).unwrap();
    let marker = dir.join(cef_marker_name());
    if cfg!(target_os = "macos") {
      fs::create_dir_all(&marker).unwrap();
      fs::write(marker.join("Chromium Embedded Framework"), payload_bytes).unwrap();
    } else {
      fs::write(&marker, payload_bytes).unwrap();
    }
    if let Some(name) = archive_name {
      fs::write(
        dir.join("archive.json"),
        serde_json::json!({
          "type": "minimal",
          "name": name,
          "sha1": "0000000000000000000000000000000000000000"
        })
        .to_string(),
      )
      .unwrap();
    }
  }

  #[test]
  fn normalize_cef_version_handles_crate_and_build_versions() {
    assert_eq!(normalize_cef_version("156.6.0+156.0.30"), "156.0.30");
    assert_eq!(normalize_cef_version("156.0.30"), "156.0.30");
    assert_eq!(
      normalize_cef_version("136.1.4+g9f26856+chromium-136.0.7103.48"),
      "136.1.4"
    );
  }

  #[test]
  fn scan_and_size_calculation_finds_versioned_and_target_distributions() {
    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("cache");
    let v1_dir = cache_root.join("154.0.34").join("cef_macos_aarch64");
    let v2_dir = cache_root.join("156.0.30").join("cef_macos_aarch64");

    create_fake_cef_dist(&v1_dir, &[1u8; 1024], None);
    create_fake_cef_dist(
      &v2_dir,
      &[2u8; 2048],
      Some("cef_binary_156.0.30+g123+chromium-156.0.0.0_macosarm64_minimal"),
    );

    let ws = tmp.path().join("workspace");
    let target_cef = ws
      .join("target")
      .join("debug")
      .join("build")
      .join("cef-dll-sys-abc123")
      .join("out")
      .join(if cfg!(target_os = "macos") {
        "cef_macos_aarch64"
      } else {
        "cef_windows_x86_64"
      });
    create_fake_cef_dist(&target_cef, &[3u8; 512], None);

    let roots = vec![("default_cache".to_string(), cache_root)];
    let found = scan_cached_distributions(&roots, Some(&ws));

    assert_eq!(found.len(), 3);
    assert_eq!(found[0].version.as_deref(), Some("154.0.34"));
    assert_eq!(found[0].size_bytes, 1024);
    assert!(found[0].valid);

    assert_eq!(found[1].version.as_deref(), Some("156.0.30"));
    assert!(found[1].size_bytes > 2048); // payload + archive.json
    assert!(found[1].valid);

    assert_eq!(found[2].source, "target/debug/build");
    assert_eq!(found[2].size_bytes, 512);
    assert!(found[2].valid);
  }

  #[test]
  fn clean_respects_dry_run_and_keep() {
    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("cache");
    let v1 = cache_root.join("154.0.34").join("cef_macos_aarch64");
    let v2 = cache_root.join("156.0.30").join("cef_macos_aarch64");

    create_fake_cef_dist(&v1, &[1u8; 128], None);
    create_fake_cef_dist(&v2, &[2u8; 256], None);

    let roots = vec![("default_cache".to_string(), cache_root.clone())];

    // Dry run removes nothing
    clean_roots(&roots, true, true, Some("156.0.30")).unwrap();
    assert!(v1.exists());
    assert!(v2.exists());

    // Actual clean with --keep 156.0.30 removes v1 and prunes empty 154.0.34 parent
    clean_roots(&roots, false, true, Some("156.0.30")).unwrap();
    assert!(!v1.exists());
    assert!(!cache_root.join("154.0.34").exists());
    assert!(v2.exists());
  }

  #[test]
  fn parse_cef_version_from_cargo_lock() {
    let tmp = TempDir::new().unwrap();
    let lock_path = tmp.path().join("Cargo.lock");
    fs::write(
      &lock_path,
      r#"
version = 4

[[package]]
name = "cef"
version = "156.6.0+156.0.30"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#,
    )
    .unwrap();

    let info = parse_cef_version_from_lock(&lock_path).unwrap();
    assert_eq!(info.crate_name, "cef");
    assert_eq!(info.crate_version, "156.6.0+156.0.30");
    assert_eq!(info.cef_version, "156.0.30");
  }
}
