// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
  collections::BTreeMap,
  fs,
  path::{Path, PathBuf},
  time::{SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use serde::{Deserialize, Serialize};
use tauri_utils::{display_path, platform::Target};
use url::Url;
use walkdir::WalkDir;

use crate::{
  Result,
  error::{Context, ErrorExt, bail},
  helpers::app_paths::resolve_tauri_dir,
};

/// CLI options for `tauri signer manifest`.
#[derive(Debug, Clone, Parser)]
#[clap(
  about = "Generate or merge an updater release manifest (latest.json)",
  disable_version_flag = true
)]
pub struct Options {
  /// Release version (semver, e.g. 2026.11.15); read from tauri.conf.json if omitted
  #[clap(long, value_name = "VERSION")]
  pub version: Option<String>,
  /// Optional release notes string
  #[clap(long, value_name = "NOTES")]
  pub notes: Option<String>,
  /// Release publication timestamp in RFC 3339 format (defaults to current UTC time)
  #[clap(long, value_name = "RFC3339")]
  pub pub_date: Option<String>,
  /// Base URL prefix used to construct artifact download URLs
  #[clap(long, value_name = "URL")]
  pub base_url: Option<String>,
  /// Output manifest path (merges into existing `platforms` map if the file already exists)
  #[clap(short, long, value_name = "PATH", default_value = "latest.json")]
  pub output: PathBuf,
  /// Platform entry in TARGET=ARTIFACT_PATH format (repeatable)
  #[clap(long = "platform", value_name = "TARGET=ARTIFACT_PATH")]
  pub platforms: Vec<String>,
  /// Explicit signature file override (SIG_PATH or TARGET=SIG_PATH, repeatable)
  #[clap(long = "sig", value_name = "SIG")]
  pub sigs: Vec<String>,
  /// Directory to auto-discover signed updater artifacts (*.sig)
  #[clap(long, value_name = "DIR")]
  pub bundle_dir: Option<PathBuf>,
}

/// Updater release manifest (`latest.json`) compatible with `tauri::updater::RemoteRelease`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifest {
  pub version: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub notes: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub pub_date: Option<String>,
  #[serde(default)]
  pub platforms: BTreeMap<String, ReleaseManifestPlatform>,
}

/// Download URL and Minisign signature entry for one platform target.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseManifestPlatform {
  pub signature: String,
  pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactKind {
  MacosAppTarGz,
  WindowsExe,
  WindowsMsi,
  WindowsNsisZip,
  WindowsMsiZip,
}

impl ArtifactKind {
  fn from_sig_file_name(file_name: &str) -> Option<Self> {
    let lower = file_name.to_ascii_lowercase();
    const SUFFIXES: &[(&str, ArtifactKind)] = &[
      (".app.tar.gz.sig", ArtifactKind::MacosAppTarGz),
      (".nsis.zip.sig", ArtifactKind::WindowsNsisZip),
      (".msi.zip.sig", ArtifactKind::WindowsMsiZip),
      (".msi.sig", ArtifactKind::WindowsMsi),
      (".exe.sig", ArtifactKind::WindowsExe),
    ];

    for (suffix, kind) in SUFFIXES {
      if lower.ends_with(suffix) {
        return Some(*kind);
      }
    }
    None
  }

  fn os(self) -> &'static str {
    match self {
      Self::MacosAppTarGz => "darwin",
      Self::WindowsExe | Self::WindowsMsi | Self::WindowsNsisZip | Self::WindowsMsiZip => {
        "windows"
      }
    }
  }

  fn installer(self) -> &'static str {
    match self {
      Self::MacosAppTarGz => "app",
      Self::WindowsExe | Self::WindowsNsisZip => "nsis",
      Self::WindowsMsi | Self::WindowsMsiZip => "msi",
    }
  }

  /// Lower number means higher preference when choosing the default `{os}-{arch}` artifact.
  fn priority(self) -> u8 {
    match self {
      Self::MacosAppTarGz | Self::WindowsExe => 0,
      Self::WindowsMsi => 1,
      Self::WindowsNsisZip => 2,
      Self::WindowsMsiZip => 3,
    }
  }
}

#[derive(Debug, Clone)]
struct DiscoveredArtifact {
  kind: ArtifactKind,
  artifact_path: PathBuf,
  sig_path: PathBuf,
}

/// Executes `tauri signer manifest`.
pub fn command(options: Options) -> Result<()> {
  let manifest = generate_or_merge_manifest(options.clone(), resolve_tauri_dir().as_deref())?;
  let json = format!(
    "{}\n",
    serde_json::to_string_pretty(&manifest).context("failed to serialize manifest JSON")?
  );

  if let Some(parent) = options.output.parent()
    && !parent.as_os_str().is_empty()
  {
    fs::create_dir_all(parent).fs_context("failed to create manifest directory", parent)?;
  }
  fs::write(&options.output, json.as_bytes())
    .fs_context("failed to write manifest file", &options.output)?;

  println!(
    "Generated updater manifest at {} ({} platform{})",
    display_path(&options.output),
    manifest.platforms.len(),
    if manifest.platforms.len() == 1 {
      ""
    } else {
      "s"
    }
  );
  Ok(())
}

fn generate_or_merge_manifest(
  options: Options,
  tauri_dir: Option<&Path>,
) -> Result<ReleaseManifest> {
  let version = resolve_version(options.version, tauri_dir)?;
  let existing = read_existing_manifest(&options.output)?;

  let mut incoming_platforms = BTreeMap::new();
  let has_platform_inputs = !options.platforms.is_empty() || options.bundle_dir.is_some();

  if has_platform_inputs {
    let base_url = match options.base_url.as_deref() {
      Some(raw) => parse_base_url(raw)?,
      None => bail!("`--base-url <URL>` is required when adding platform artifacts"),
    };

    if let Some(bundle_dir) = &options.bundle_dir {
      let discovered = discover_bundle_dir(bundle_dir, &base_url)?;
      incoming_platforms.extend(discovered);
    }

    let explicit_platforms = parse_explicit_platforms(&options.platforms)?;
    let sig_overrides = parse_sig_overrides(&options.sigs, &explicit_platforms)?;

    for (index, (target, artifact_path)) in explicit_platforms.iter().enumerate() {
      let sig_path = resolve_sig_path(
        target,
        index,
        artifact_path,
        &sig_overrides,
        options.bundle_dir.as_deref(),
      )?;
      let signature = read_signature_file(&sig_path)?;
      let url = build_artifact_url(&base_url, artifact_path)?;
      incoming_platforms.insert(target.clone(), ReleaseManifestPlatform { signature, url });
    }
  } else if !options.sigs.is_empty() {
    bail!("`--sig` requires at least one `--platform <TARGET=ARTIFACT_PATH>`");
  }

  let (mut platforms, notes, pub_date) = match existing {
    Some(prev) => {
      let notes = options.notes.or(prev.notes);
      let pub_date = match options.pub_date {
        Some(raw) => Some(validate_rfc3339(&raw)?),
        None if prev.version == version && prev.pub_date.is_some() => prev.pub_date,
        None => Some(current_utc_rfc3339()),
      };
      (prev.platforms, notes, pub_date)
    }
    None => {
      let pub_date = match options.pub_date {
        Some(raw) => Some(validate_rfc3339(&raw)?),
        None => Some(current_utc_rfc3339()),
      };
      (BTreeMap::new(), options.notes, pub_date)
    }
  };

  platforms.extend(incoming_platforms);

  if platforms.is_empty() {
    bail!("no platform entries found; pass `--platform <TARGET=ARTIFACT_PATH>` or `--bundle-dir <DIR>`");
  }

  Ok(ReleaseManifest {
    version,
    notes,
    pub_date,
    platforms,
  })
}

fn read_existing_manifest(path: &Path) -> Result<Option<ReleaseManifest>> {
  if !path.exists() {
    return Ok(None);
  }
  let raw = fs::read_to_string(path).fs_context("failed to read existing manifest", path)?;
  let manifest: ReleaseManifest = serde_json::from_str(&raw)
    .with_context(|| format!("failed to parse existing manifest `{}`", path.display()))?;
  Ok(Some(manifest))
}

fn resolve_version(explicit: Option<String>, tauri_dir: Option<&Path>) -> Result<String> {
  if let Some(raw) = explicit {
    return validate_version(&raw);
  }

  let tauri_dir = tauri_dir.context(
    "missing release version; pass `--version <VERSION>` or run inside a Tauri project containing `tauri.conf.json`",
  )?;

  let (config_value, config_path) =
    tauri_utils::config::parse::parse_value(Target::current(), tauri_dir.join("tauri.conf.json"))
      .context("failed to read Tauri configuration for version")?;

  let raw_version = config_value
    .get("version")
    .and_then(|value| value.as_str())
    .with_context(|| {
      format!(
        "`version` is not set in `{}`; pass `--version <VERSION>`",
        config_path.display()
      )
    })?;

  if validate_version(raw_version).is_ok() {
    return Ok(raw_version.trim().to_string());
  }

  // `tauri.conf.json` allows `version` to reference a relative `package.json`.
  if let Some(config_dir) = config_path.parent() {
    let referenced_path = config_dir.join(raw_version);
    if referenced_path.is_file() {
      let pkg_raw = fs::read_to_string(&referenced_path)
        .fs_context("failed to read version reference file", &referenced_path)?;
      let pkg_json: serde_json::Value = serde_json::from_str(&pkg_raw).with_context(|| {
        format!(
          "failed to parse version reference `{}` as JSON",
          referenced_path.display()
        )
      })?;
      if let Some(pkg_version) = pkg_json.get("version").and_then(|v| v.as_str()) {
        return validate_version(pkg_version);
      }
    }
  }

  validate_version(raw_version)
}

fn validate_version(raw: &str) -> Result<String> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    bail!("release version cannot be empty");
  }
  let semver_candidate = trimmed.trim_start_matches('v');
  semver::Version::parse(semver_candidate)
    .with_context(|| format!("invalid semver release version `{trimmed}`"))?;
  Ok(trimmed.to_string())
}

fn parse_base_url(raw: &str) -> Result<Url> {
  let url = Url::parse(raw.trim()).with_context(|| format!("invalid `--base-url` `{raw}`"))?;
  if url.cannot_be_a_base() {
    bail!("`--base-url` `{raw}` must be a hierarchical URL such as `https://example.com/releases`");
  }
  Ok(url)
}

fn build_artifact_url(base_url: &Url, artifact_path: &Path) -> Result<String> {
  let file_name = artifact_path
    .file_name()
    .and_then(|name| name.to_str())
    .filter(|name| !name.is_empty())
    .with_context(|| format!("artifact path `{}` has no file name", artifact_path.display()))?;

  let mut url = base_url.clone();
  {
    let mut segments = url
      .path_segments_mut()
      .map_err(|_| crate::Error::GenericError(format!("invalid base URL `{base_url}`")))?;
    segments.pop_if_empty();
    segments.push(file_name);
  }
  Ok(url.into())
}

fn parse_explicit_platforms(raw_platforms: &[String]) -> Result<Vec<(String, PathBuf)>> {
  let mut parsed = Vec::with_capacity(raw_platforms.len());
  for entry in raw_platforms {
    let Some((target, artifact)) = entry.split_once('=') else {
      bail!(
        "invalid `--platform` value `{entry}`; expected `TARGET=ARTIFACT_PATH` (for example `darwin-aarch64=Bricks.app.tar.gz`)"
      );
    };
    let target = target.trim();
    let artifact = artifact.trim();
    if target.is_empty() || artifact.is_empty() {
      bail!("invalid `--platform` value `{entry}`; both target and artifact path must be non-empty");
    }
    parsed.push((target.to_string(), PathBuf::from(artifact)));
  }
  Ok(parsed)
}

#[derive(Default)]
struct SigOverrides {
  by_target: BTreeMap<String, PathBuf>,
  by_index: BTreeMap<usize, PathBuf>,
}

fn parse_sig_overrides(
  raw_sigs: &[String],
  platforms: &[(String, PathBuf)],
) -> Result<SigOverrides> {
  let mut overrides = SigOverrides::default();
  let mut positional = Vec::new();

  for entry in raw_sigs {
    if let Some((target, sig_path)) = entry.split_once('=') {
      let target = target.trim();
      let sig_path = sig_path.trim();
      if target.is_empty() || sig_path.is_empty() {
        bail!("invalid `--sig` value `{entry}`; both target and signature path must be non-empty");
      }
      overrides
        .by_target
        .insert(target.to_string(), PathBuf::from(sig_path));
    } else {
      let sig_path = entry.trim();
      if sig_path.is_empty() {
        bail!("`--sig` path cannot be empty");
      }
      positional.push(PathBuf::from(sig_path));
    }
  }

  if !positional.is_empty() {
    if platforms.is_empty() {
      bail!("`--sig` without `TARGET=` requires `--platform <TARGET=ARTIFACT_PATH>`");
    }
    if positional.len() != 1 && positional.len() != platforms.len() {
      bail!(
        "received {} positional `--sig` argument(s) for {} `--platform` argument(s); pass one `--sig` per `--platform` or use `--sig TARGET=SIG_PATH`",
        positional.len(),
        platforms.len()
      );
    }
    for (idx, path) in positional.into_iter().enumerate() {
      overrides.by_index.insert(idx, path);
    }
  }

  Ok(overrides)
}

fn resolve_sig_path(
  target: &str,
  index: usize,
  artifact_path: &Path,
  sig_overrides: &SigOverrides,
  bundle_dir: Option<&Path>,
) -> Result<PathBuf> {
  if let Some(path) = sig_overrides.by_target.get(target) {
    return Ok(path.clone());
  }
  if let Some(path) = sig_overrides.by_index.get(&index) {
    return Ok(path.clone());
  }

  let default_sig_path = append_sig_extension(artifact_path);
  if default_sig_path.is_file() {
    return Ok(default_sig_path);
  }

  if let Some(dir) = bundle_dir
    && let Some(file_name) = artifact_path.file_name().and_then(|n| n.to_str())
  {
    let expected_sig_name = format!("{file_name}.sig");
    if let Some(found) = find_sig_in_dir(dir, &expected_sig_name)? {
      return Ok(found);
    }
  }

  Ok(default_sig_path)
}

fn append_sig_extension(artifact_path: &Path) -> PathBuf {
  PathBuf::from(format!("{}.sig", artifact_path.display()))
}

fn find_sig_in_dir(bundle_dir: &Path, expected_sig_name: &str) -> Result<Option<PathBuf>> {
  let mut matches = Vec::new();
  for entry in walk_bundle_dir(bundle_dir) {
    let entry = entry.context("failed to traverse bundle directory")?;
    if entry.file_type().is_file()
      && entry.file_name().to_str() == Some(expected_sig_name)
    {
      matches.push(entry.into_path());
    }
  }

  matches.sort();
  match matches.len() {
    0 => Ok(None),
    1 => Ok(Some(matches.remove(0))),
    _ => bail!(
      "multiple signature files named `{expected_sig_name}` found in `{}`; pass `--sig {expected_sig_name}` or a full artifact path",
      bundle_dir.display()
    ),
  }
}

fn read_signature_file(path: &Path) -> Result<String> {
  let raw = fs::read_to_string(path).fs_context("failed to read signature file", path)?;
  let trimmed = raw.trim().to_string();
  if trimmed.is_empty() {
    bail!("signature file `{}` is empty", path.display());
  }
  Ok(trimmed)
}

fn walk_bundle_dir(bundle_dir: &Path) -> impl Iterator<Item = walkdir::Result<walkdir::DirEntry>> {
  WalkDir::new(bundle_dir)
    .into_iter()
    .filter_entry(|entry| {
      // Never descend into `.app` macOS application bundles alongside `.app.tar.gz`.
      !(entry.file_type().is_dir() && entry.path().extension().is_some_and(|ext| ext == "app"))
    })
}

fn discover_bundle_dir(
  bundle_dir: &Path,
  base_url: &Url,
) -> Result<BTreeMap<String, ReleaseManifestPlatform>> {
  if !bundle_dir.is_dir() {
    bail!("bundle directory `{}` does not exist or is not a directory", bundle_dir.display());
  }

  let mut sig_files = Vec::new();
  for entry in walk_bundle_dir(bundle_dir) {
    let entry = entry.context("failed to read bundle directory")?;
    if !entry.file_type().is_file() {
      continue;
    }
    let Some(file_name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
      continue;
    };
    let Some(kind) = ArtifactKind::from_sig_file_name(&file_name) else {
      continue;
    };
    let sig_path = entry.into_path();
    let artifact_path = sig_path.with_file_name(&file_name[..file_name.len() - 4]);
    sig_files.push(DiscoveredArtifact {
      kind,
      artifact_path,
      sig_path,
    });
  }

  sig_files.sort_by(|a, b| a.sig_path.cmp(&b.sig_path));

  if sig_files.is_empty() {
    bail!(
      "no signed updater artifacts (*.app.tar.gz.sig, *.msi.sig, *.nsis.zip.sig, *.exe.sig) found in `{}`",
      bundle_dir.display()
    );
  }

  let mut grouped: BTreeMap<String, Vec<DiscoveredArtifact>> = BTreeMap::new();
  for item in sig_files {
    let rel_path = item
      .artifact_path
      .strip_prefix(bundle_dir)
      .unwrap_or(&item.artifact_path);
    let arches = infer_arches(&item.artifact_path, rel_path, item.kind.os())?;
    for arch in arches {
      let platform_key = format!("{}-{arch}", item.kind.os());
      grouped.entry(platform_key).or_default().push(item.clone());
    }
  }

  let mut platforms = BTreeMap::new();
  for (platform_key, mut artifacts) in grouped {
    artifacts.sort_by(|a, b| {
      a.kind
        .priority()
        .cmp(&b.kind.priority())
        .then_with(|| a.artifact_path.cmp(&b.artifact_path))
    });

    let primary = &artifacts[0];
    let primary_entry = ReleaseManifestPlatform {
      signature: read_signature_file(&primary.sig_path)?,
      url: build_artifact_url(base_url, &primary.artifact_path)?,
    };
    platforms.insert(platform_key.clone(), primary_entry);

    // When multiple distinct installer formats exist for one OS/arch (e.g. both NSIS and MSI),
    // also publish installer-qualified keys that `tauri::updater` checks ahead of `{os}-{arch}`.
    let mut by_installer: BTreeMap<&'static str, &DiscoveredArtifact> = BTreeMap::new();
    for artifact in &artifacts {
      by_installer
        .entry(artifact.kind.installer())
        .or_insert(artifact);
    }
    if by_installer.len() > 1 {
      for (installer, artifact) in by_installer {
        let entry = ReleaseManifestPlatform {
          signature: read_signature_file(&artifact.sig_path)?,
          url: build_artifact_url(base_url, &artifact.artifact_path)?,
        };
        platforms.insert(format!("{platform_key}-{installer}"), entry);
      }
    }
  }

  Ok(platforms)
}

fn infer_arches(
  artifact_path: &Path,
  rel_path: &Path,
  os: &str,
) -> Result<Vec<&'static str>> {
  if let Some(file_name) = artifact_path.file_name().and_then(|n| n.to_str())
    && let Some(arches) = arches_from_str(file_name, os)
  {
    return Ok(arches);
  }

  if let Some(rel_str) = rel_path.to_str()
    && let Some(arches) = arches_from_str(rel_str, os)
  {
    return Ok(arches);
  }

  let matches_host_os =
    (os == "darwin" && cfg!(target_os = "macos")) || (os == "windows" && cfg!(target_os = "windows"));
  if matches_host_os && let Some(host_arch) = host_updater_arch() {
    return Ok(vec![host_arch]);
  }

  bail!(
    "could not infer target architecture for `{}`; include an architecture token (such as `aarch64`, `arm64`, `x64`, or `x86_64`) or pass `--platform TARGET=ARTIFACT_PATH`",
    artifact_path.display()
  )
}

fn arches_from_str(input: &str, os: &str) -> Option<Vec<&'static str>> {
  let lower = input.to_ascii_lowercase();
  let tokens: Vec<&str> = lower
    .split(|c: char| !c.is_ascii_alphanumeric())
    .filter(|token| !token.is_empty())
    .collect();

  if tokens
    .iter()
    .any(|token| matches!(*token, "aarch64" | "arm64"))
  {
    return Some(vec!["aarch64"]);
  }

  let is_x86_64 = tokens
    .iter()
    .any(|token| matches!(*token, "x64" | "amd64" | "win64"))
    || tokens
      .windows(2)
      .any(|pair| pair[0] == "x86" && pair[1] == "64");
  if is_x86_64 {
    return Some(vec!["x86_64"]);
  }

  if os == "darwin" && tokens.contains(&"universal") {
    return Some(vec!["aarch64", "x86_64"]);
  }

  let is_i686 = tokens
    .iter()
    .enumerate()
    .any(|(idx, token)| {
      matches!(*token, "i686" | "i386" | "win32")
        || (*token == "x86" && tokens.get(idx + 1).copied() != Some("64"))
    });
  if is_i686 {
    return Some(vec!["i686"]);
  }

  None
}

fn host_updater_arch() -> Option<&'static str> {
  match std::env::consts::ARCH {
    "aarch64" => Some("aarch64"),
    "x86_64" => Some("x86_64"),
    "x86" => Some("i686"),
    _ => None,
  }
}

fn current_utc_rfc3339() -> String {
  let secs = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .expect("system clock is before Unix epoch")
    .as_secs();
  format_unix_secs_rfc3339(secs)
}

fn format_unix_secs_rfc3339(secs: u64) -> String {
  let days = (secs / 86_400) as i64;
  let rem = secs % 86_400;
  let hour = rem / 3_600;
  let minute = (rem % 3_600) / 60;
  let second = rem % 60;

  // Howard Hinnant's civil-from-days algorithm relative to 1970-01-01.
  let z = days + 719_468;
  let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
  let doe = (z - era * 146_097) as u64;
  let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
  let y = yoe as i64 + era * 400;
  let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  let mp = (5 * doy + 2) / 153;
  let d = doy - (153 * mp + 2) / 5 + 1;
  let m = if mp < 10 { mp + 3 } else { mp - 9 };
  let y = y + i64::from(m <= 2);

  format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn validate_rfc3339(raw: &str) -> Result<String> {
  let trimmed = raw.trim();
  let bytes = trimmed.as_bytes();
  if bytes.len() < 20 {
    bail!("invalid RFC 3339 `--pub-date` `{trimmed}`");
  }

  let parse_digits = |slice: &str| -> Option<u32> {
    if slice.bytes().all(|b| b.is_ascii_digit()) {
      slice.parse().ok()
    } else {
      None
    }
  };

  if bytes[4] != b'-'
    || bytes[7] != b'-'
    || !matches!(bytes[10], b'T' | b't')
    || bytes[13] != b':'
    || bytes[16] != b':'
  {
    bail!("invalid RFC 3339 `--pub-date` `{trimmed}`");
  }

  let year = parse_digits(&trimmed[0..4]);
  let month = parse_digits(&trimmed[5..7]);
  let day = parse_digits(&trimmed[8..10]);
  let hour = parse_digits(&trimmed[11..13]);
  let minute = parse_digits(&trimmed[14..16]);
  let second = parse_digits(&trimmed[17..19]);

  let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) =
    (year, month, day, hour, minute, second)
  else {
    bail!("invalid RFC 3339 `--pub-date` `{trimmed}`");
  };

  if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 60 {
    bail!("invalid RFC 3339 `--pub-date` `{trimmed}`");
  }

  let is_leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
  let max_day = match month {
    1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
    4 | 6 | 9 | 11 => 30,
    2 if is_leap => 29,
    2 => 28,
    _ => unreachable!(),
  };
  if !(1..=max_day).contains(&day) {
    bail!("invalid calendar day in `--pub-date` `{trimmed}`");
  }

  let mut rest = &trimmed[19..];
  if let Some(after_dot) = rest.strip_prefix('.') {
    let frac_len = after_dot
      .bytes()
      .take_while(|b| b.is_ascii_digit())
      .count();
    if frac_len == 0 {
      bail!("invalid fractional seconds in `--pub-date` `{trimmed}`");
    }
    rest = &after_dot[frac_len..];
  }

  let valid_tz = if matches!(rest, "Z" | "z") {
    true
  } else if rest.len() == 6
    && matches!(rest.as_bytes()[0], b'+' | b'-')
    && rest.as_bytes()[3] == b':'
  {
    matches!(
      (parse_digits(&rest[1..3]), parse_digits(&rest[4..6])),
      (Some(tz_h), Some(tz_m)) if tz_h <= 23 && tz_m <= 59
    )
  } else {
    false
  };

  if !valid_tz {
    bail!("invalid timezone offset in `--pub-date` `{trimmed}`");
  }

  Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;
  use clap::CommandFactory;

  #[test]
  fn clap_cli_parses_manifest_without_flag_conflicts() {
    crate::Cli::command().debug_assert();
    super::super::Cli::command().debug_assert();

    assert!(
      crate::Cli::try_parse_from([
        "signer",
        "manifest",
        "--version",
        "2026.11.15",
        "--notes",
        "Release notes",
        "--pub-date",
        "2026-11-28T18:00:00Z",
        "--base-url",
        "https://releases.example.com/v2026.11.15",
        "--output",
        "dist/latest.json",
        "--platform",
        "darwin-aarch64=Bricks_aarch64.app.tar.gz",
        "--sig",
        "Bricks_aarch64.app.tar.gz.sig",
        "--bundle-dir",
        "target/release/bundle",
      ])
      .is_ok(),
      "root CLI should parse `signer manifest` arguments cleanly"
    );

    let parsed = super::super::Cli::try_parse_from([
      "signer",
      "manifest",
      "--version",
      "2026.11.15",
      "--notes",
      "Release notes",
      "--pub-date",
      "2026-11-28T18:00:00Z",
      "--base-url",
      "https://releases.example.com/v2026.11.15",
      "--output",
      "dist/latest.json",
      "--platform",
      "darwin-aarch64=Bricks_aarch64.app.tar.gz",
      "--sig",
      "Bricks_aarch64.app.tar.gz.sig",
      "--bundle-dir",
      "target/release/bundle",
    ])
    .expect("manifest CLI arguments should parse cleanly");

    let super::super::Commands::Manifest(opts) = parsed.command else {
      panic!("expected signer manifest command");
    };

    assert_eq!(opts.version.as_deref(), Some("2026.11.15"));
    assert_eq!(opts.notes.as_deref(), Some("Release notes"));
    assert_eq!(opts.pub_date.as_deref(), Some("2026-11-28T18:00:00Z"));
    assert_eq!(
      opts.base_url.as_deref(),
      Some("https://releases.example.com/v2026.11.15")
    );
    assert_eq!(opts.output, PathBuf::from("dist/latest.json"));
    assert_eq!(
      opts.platforms,
      vec!["darwin-aarch64=Bricks_aarch64.app.tar.gz"]
    );
    assert_eq!(opts.sigs, vec!["Bricks_aarch64.app.tar.gz.sig"]);
    assert_eq!(opts.bundle_dir, Some(PathBuf::from("target/release/bundle")));
  }

  #[test]
  fn generates_fresh_manifest_and_reads_sig_files() {
    let dir = tempfile::tempdir().unwrap();
    let mac_artifact = dir.path().join("Bricks_aarch64.app.tar.gz");
    let mac_sig = dir.path().join("Bricks_aarch64.app.tar.gz.sig");
    fs::write(&mac_sig, "bWFjLXNpZw==\n").unwrap();

    let output = dir.path().join("nested").join("latest.json");

    command(Options {
      version: Some("2026.11.15".into()),
      notes: Some("Initial release".into()),
      pub_date: Some("2026-11-28T18:00:00Z".into()),
      base_url: Some("https://github.com/AshlarAI/Bricks/releases/download/v2026.11.15/".into()),
      output: output.clone(),
      platforms: vec![format!("darwin-aarch64={}", mac_artifact.display())],
      sigs: vec![],
      bundle_dir: None,
    })
    .unwrap();

    let json: serde_json::Value =
      serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(
      json,
      serde_json::json!({
        "version": "2026.11.15",
        "notes": "Initial release",
        "pub_date": "2026-11-28T18:00:00Z",
        "platforms": {
          "darwin-aarch64": {
            "signature": "bWFjLXNpZw==",
            "url": "https://github.com/AshlarAI/Bricks/releases/download/v2026.11.15/Bricks_aarch64.app.tar.gz"
          }
        }
      })
    );
  }

  #[test]
  fn merges_incrementally_preserving_existing_platforms() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("latest.json");

    let mac_artifact = dir.path().join("Bricks_aarch64.app.tar.gz");
    fs::write(dir.path().join("Bricks_aarch64.app.tar.gz.sig"), "mac-sig").unwrap();

    command(Options {
      version: Some("2026.11.15".into()),
      notes: Some("Multi-OS release".into()),
      pub_date: Some("2026-11-28T18:00:00Z".into()),
      base_url: Some("https://releases.example.com/v2026.11.15".into()),
      output: output.clone(),
      platforms: vec![format!("darwin-aarch64={}", mac_artifact.display())],
      sigs: vec![],
      bundle_dir: None,
    })
    .unwrap();

    let win_artifact = dir.path().join("Bricks_x64-setup.exe");
    fs::write(dir.path().join("Bricks_x64-setup.exe.sig"), "win-sig").unwrap();

    // Second CI job runs later for Windows without re-passing --notes or --pub-date.
    command(Options {
      version: Some("2026.11.15".into()),
      notes: None,
      pub_date: None,
      base_url: Some("https://releases.example.com/v2026.11.15".into()),
      output: output.clone(),
      platforms: vec![format!("windows-x86_64={}", win_artifact.display())],
      sigs: vec![],
      bundle_dir: None,
    })
    .unwrap();

    let merged: ReleaseManifest =
      serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(merged.version, "2026.11.15");
    assert_eq!(merged.notes.as_deref(), Some("Multi-OS release"));
    assert_eq!(merged.pub_date.as_deref(), Some("2026-11-28T18:00:00Z"));
    assert_eq!(merged.platforms.len(), 2);
    assert_eq!(
      merged.platforms.get("darwin-aarch64"),
      Some(&ReleaseManifestPlatform {
        signature: "mac-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks_aarch64.app.tar.gz".into(),
      })
    );
    assert_eq!(
      merged.platforms.get("windows-x86_64"),
      Some(&ReleaseManifestPlatform {
        signature: "win-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks_x64-setup.exe".into(),
      })
    );
  }

  #[test]
  fn supports_explicit_sig_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let custom_sig = dir.path().join("custom.sig");
    fs::write(&custom_sig, "override-sig").unwrap();

    let output = dir.path().join("latest.json");
    command(Options {
      version: Some("1.0.0".into()),
      notes: None,
      pub_date: Some("2026-11-28T18:00:00Z".into()),
      base_url: Some("https://releases.example.com/v1.0.0".into()),
      output: output.clone(),
      platforms: vec!["darwin-aarch64=Bricks_aarch64.app.tar.gz".into()],
      sigs: vec![format!("darwin-aarch64={}", custom_sig.display())],
      bundle_dir: None,
    })
    .unwrap();

    let manifest: ReleaseManifest =
      serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(
      manifest.platforms["darwin-aarch64"].signature,
      "override-sig"
    );
  }

  #[test]
  fn auto_discovers_signed_artifacts_from_bundle_dir() {
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundles");
    let mac_dir = bundle_dir
      .join("aarch64-apple-darwin")
      .join("release")
      .join("bundle")
      .join("macos");
    let nsis_dir = bundle_dir
      .join("x86_64-pc-windows-msvc")
      .join("release")
      .join("bundle")
      .join("nsis");
    let msi_dir = bundle_dir
      .join("x86_64-pc-windows-msvc")
      .join("release")
      .join("bundle")
      .join("msi");
    let app_contents = mac_dir.join("Bricks.app").join("Contents");
    fs::create_dir_all(&app_contents).unwrap();
    fs::create_dir_all(&nsis_dir).unwrap();
    fs::create_dir_all(&msi_dir).unwrap();

    // Ensure files inside `.app` directories are skipped cleanly.
    fs::write(app_contents.join("ignored.exe.sig"), "ignored").unwrap();

    fs::write(mac_dir.join("Bricks.app.tar.gz"), b"mac").unwrap();
    fs::write(mac_dir.join("Bricks.app.tar.gz.sig"), "mac-arm64-sig").unwrap();

    fs::write(nsis_dir.join("Bricks_2026.11.15_x64-setup.exe"), b"exe").unwrap();
    fs::write(
      nsis_dir.join("Bricks_2026.11.15_x64-setup.exe.sig"),
      "win-nsis-sig",
    )
    .unwrap();
    fs::write(
      nsis_dir.join("Bricks_2026.11.15_x64-setup.nsis.zip.sig"),
      "win-nsis-zip-sig",
    )
    .unwrap();

    fs::write(msi_dir.join("Bricks_2026.11.15_x64_en-US.msi.sig"), "win-msi-sig").unwrap();

    let output = dir.path().join("latest.json");
    command(Options {
      version: Some("2026.11.15".into()),
      notes: None,
      pub_date: Some("2026-11-28T18:00:00Z".into()),
      base_url: Some("https://releases.example.com/v2026.11.15".into()),
      output: output.clone(),
      platforms: vec![],
      sigs: vec![],
      bundle_dir: Some(bundle_dir),
    })
    .unwrap();

    let manifest: ReleaseManifest =
      serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();

    assert_eq!(
      manifest.platforms.get("darwin-aarch64"),
      Some(&ReleaseManifestPlatform {
        signature: "mac-arm64-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks.app.tar.gz".into(),
      })
    );
    // `.exe` takes priority over `.msi` and `.nsis.zip` for the canonical `windows-x86_64` key.
    assert_eq!(
      manifest.platforms.get("windows-x86_64"),
      Some(&ReleaseManifestPlatform {
        signature: "win-nsis-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks_2026.11.15_x64-setup.exe".into(),
      })
    );
    // Installer-specific entries are also populated when both NSIS and MSI artifacts exist.
    assert_eq!(
      manifest.platforms.get("windows-x86_64-nsis"),
      Some(&ReleaseManifestPlatform {
        signature: "win-nsis-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks_2026.11.15_x64-setup.exe".into(),
      })
    );
    assert_eq!(
      manifest.platforms.get("windows-x86_64-msi"),
      Some(&ReleaseManifestPlatform {
        signature: "win-msi-sig".into(),
        url: "https://releases.example.com/v2026.11.15/Bricks_2026.11.15_x64_en-US.msi".into(),
      })
    );
  }

  #[test]
  fn resolves_version_from_tauri_conf_json() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
      dir.path().join("tauri.conf.json"),
      r#"{"version": "2026.11.15"}"#,
    )
    .unwrap();

    let version = resolve_version(None, Some(dir.path())).unwrap();
    assert_eq!(version, "2026.11.15");

    // Also test relative package.json version reference.
    let nested = tempfile::tempdir().unwrap();
    let src_tauri = nested.path().join("src-tauri");
    fs::create_dir_all(&src_tauri).unwrap();
    fs::write(
      nested.path().join("package.json"),
      r#"{"name": "bricks", "version": "2026.12.1"}"#,
    )
    .unwrap();
    fs::write(
      src_tauri.join("tauri.conf.json"),
      r#"{"version": "../package.json"}"#,
    )
    .unwrap();

    let resolved = resolve_version(None, Some(&src_tauri)).unwrap();
    assert_eq!(resolved, "2026.12.1");
  }

  #[test]
  fn formats_and_validates_rfc3339_timestamps() {
    assert_eq!(format_unix_secs_rfc3339(0), "1970-01-01T00:00:00Z");
    // 2024-02-29T23:59:59Z (leap year)
    assert_eq!(
      format_unix_secs_rfc3339(1_709_251_199),
      "2024-02-29T23:59:59Z"
    );
    assert_eq!(
      format_unix_secs_rfc3339(1_795_888_800),
      "2026-11-28T18:00:00Z"
    );

    assert!(validate_rfc3339("2026-11-28T18:00:00Z").is_ok());
    assert!(validate_rfc3339("2026-11-28T18:00:00.123+02:00").is_ok());
    assert!(validate_rfc3339("2025-02-29T00:00:00Z").is_err());
    assert!(validate_rfc3339("not-a-timestamp").is_err());
  }
}
