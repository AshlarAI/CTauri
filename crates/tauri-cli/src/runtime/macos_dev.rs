// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use crate::helpers::app_paths::Dirs;
use crate::interface::{
  AppInterface, AppSettings, ExitReason, Options,
  rust::{DevChild, RustAppSettings, RustupTarget, tauri_config_to_bundle_settings},
};
use crate::{CommandExt, error::Context};

use serde::{Deserialize, Serialize};
use shared_child::SharedChild;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const CEF_FRAMEWORK: &str = "Chromium Embedded Framework.framework";
const CEF_HELPER_SUFFIXES: [&str; 5] = ["", " (GPU)", " (Renderer)", " (Plugin)", " (Alerts)"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DevBundleMarker {
  cef_path: String,
  product_name: String,
  identifier: String,
  exec_name: String,
}

fn marker_path_for(bundle_root: &Path, exec_name: &str) -> PathBuf {
  bundle_root.join(format!(".{exec_name}.ctauri-dev-marker.json"))
}

fn has_valid_cef_layout(app_bundle_path: &Path, exec_name: &str) -> bool {
  let contents = app_bundle_path.join("Contents");
  let frameworks = contents.join("Frameworks");
  if !contents.join("Info.plist").is_file() || !frameworks.join(CEF_FRAMEWORK).is_dir() {
    return false;
  }
  CEF_HELPER_SUFFIXES.iter().all(|suffix| {
    frameworks
      .join(format!("{exec_name} Helper{suffix}.app"))
      .is_dir()
  })
}

fn can_reuse_dev_bundle(
  app_bundle_path: &Path,
  marker_path: &Path,
  expected: &DevBundleMarker,
) -> bool {
  if !has_valid_cef_layout(app_bundle_path, &expected.exec_name) {
    return false;
  }
  let Ok(raw) = std::fs::read_to_string(marker_path) else {
    return false;
  };
  let Ok(existing) = serde_json::from_str::<DevBundleMarker>(&raw) else {
    return false;
  };
  &existing == expected
}

fn update_dev_binary_incrementally(
  app_bundle_path: &Path,
  bin_path: &Path,
  exec_name: &str,
) -> crate::Result<()> {
  let macos_dir = app_bundle_path.join("Contents/MacOS");
  std::fs::create_dir_all(&macos_dir)
    .with_context(|| format!("failed to create {}", macos_dir.display()))?;
  let dest = macos_dir.join(exec_name);
  std::fs::copy(bin_path, &dest).with_context(|| {
    format!(
      "failed to copy updated dev binary from {} to {}",
      bin_path.display(),
      dest.display()
    )
  })?;

  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(&dest) {
      let mut perms = meta.permissions();
      perms.set_mode(0o755);
      let _ = std::fs::set_permissions(&dest, perms);
    }
  }

  // Re-sign ad-hoc quickly so macOS Gatekeeper / AMFI accepts the updated main binary
  // without touching the already-signed CEF framework and helper apps.
  let _ = Command::new("codesign")
    .args(["--force", "--sign", "-"])
    .arg(&dest)
    .output();

  Ok(())
}

/// Runs the app in dev mode from inside an `.app` bundle: builds it, bundles it
/// (incrementally reusing the CEF framework and helper apps when unchanged),
/// and launches the bundled executable.
///
/// Used for runtimes that cannot run as a bare executable on macOS,
/// see [`Runtime::macos_dev_in_app_bundle`](super::Runtime::macos_dev_in_app_bundle).
#[allow(clippy::too_many_arguments)]
pub fn run_dev_in_app_bundle<F: Fn(Option<i32>, ExitReason) + Send + Sync + 'static>(
  app_settings: &RustAppSettings,
  options: Options,
  run_args: &[String],
  available_targets: &mut Option<Vec<RustupTarget>>,
  config_features: Vec<String>,
  on_exit: F,
  interface: &AppInterface,
  dirs: &Dirs,
) -> crate::Result<DevChild> {
  // Build the app
  let mut build_cmd = crate::interface::rust::cargo_command(
    false,
    options.clone(),
    available_targets,
    config_features.clone(),
  )?;
  build_cmd.env("CARGO_TERM_PROGRESS_WIDTH", "80");
  build_cmd.env("CARGO_TERM_PROGRESS_WHEN", "always");
  match build_cmd.piped() {
    Ok(status) if status.success() => {}
    Ok(status) => {
      return Err(crate::Error::CommandFailed {
        command: build_cmd.get_program().to_string_lossy().into_owned(),
        error: std::io::Error::other(format!("exit with status {status}")),
      });
    }
    Err(e) => {
      return Err(crate::Error::CommandFailed {
        command: build_cmd.get_program().to_string_lossy().into_owned(),
        error: e,
      });
    }
  }

  let out_dir = app_settings.out_dir(&options, dirs.tauri)?;
  let bin_path = app_settings.app_binary_path(&options, dirs.tauri)?;
  let exec_name = bin_path
    .file_name()
    .and_then(|s| s.to_str())
    .ok_or_else(|| crate::Error::GenericError("failed to determine executable name".into()))?;

  let target = if let Some(target) = options.target.clone() {
    target
  } else {
    tauri_utils::platform::target_triple().context("failed to get target triple")?
  };

  let mut merged_features = config_features;
  merged_features.extend(options.features.clone());

  let config = crate::helpers::config::get_config(
    tauri_utils::platform::Target::MacOS,
    &options.config.iter().map(|c| &c.0).collect::<Vec<_>>(),
    dirs.tauri,
  )?;

  let product_name = config
    .product_name
    .clone()
    .unwrap_or_else(|| exec_name.to_string());
  let bundle_root = out_dir.join("bundle/macos");
  let expected_app_bundle = bundle_root.join(format!("{product_name}.app"));
  let marker_path = marker_path_for(&bundle_root, exec_name);
  let expected_marker = DevBundleMarker {
    cef_path: super::cef::cef_path_env().to_string_lossy().into_owned(),
    product_name: product_name.clone(),
    identifier: config.identifier.clone(),
    exec_name: exec_name.to_string(),
  };

  let app_bundle_path =
    if !options.full_bundle && can_reuse_dev_bundle(&expected_app_bundle, &marker_path, &expected_marker) {
      log::info!(
        action = "Bundling";
        "Reusing existing macOS CEF dev bundle at {} (incremental binary update)",
        expected_app_bundle.display()
      );
      update_dev_binary_incrementally(&expected_app_bundle, &bin_path, exec_name)?;
      expected_app_bundle
    } else {
      if let Some(before_bundle) = config.build.before_bundle_command.clone() {
        crate::helpers::run_hook(
          "beforeBundleCommand",
          before_bundle,
          interface,
          options.debug,
          dirs.frontend,
        )?;
      }

      let arch64bits = target.starts_with("x86_64")
        || target.starts_with("aarch64")
        || target.starts_with("riscv64");

      let bundle_settings = tauri_config_to_bundle_settings(
        app_settings,
        &merged_features,
        &config,
        dirs.tauri,
        config.bundle.clone(),
        None,
        arch64bits,
        &options.args,
      )?;
      let mut settings = tauri_bundler::bundle::SettingsBuilder::new()
        .package_settings(app_settings.get_package_settings())
        .bundle_settings(bundle_settings)
        .binaries(app_settings.get_binaries(&options, dirs.tauri)?)
        .project_out_directory(out_dir)
        .target(target)
        .package_types(vec![tauri_bundler::bundle::PackageType::MacOsBundle])
        .build()
        .context("failed to build bundler settings")?;

      settings.set_log_level(log::Level::Info);

      let bundles = tauri_bundler::bundle_project(&settings)
        .map_err(Box::new)
        .context("failed to bundle app")?;

      let built_path = bundles
        .first()
        .and_then(|b| b.bundle_paths.first())
        .ok_or_else(|| crate::Error::GenericError("no bundle created".into()))?
        .clone();

      if let Some(parent) = marker_path.parent() {
        let _ = std::fs::create_dir_all(parent);
      }
      if let Ok(json) = serde_json::to_vec_pretty(&expected_marker) {
        let _ = std::fs::write(&marker_path, json);
      }

      built_path
    };

  // Launch the app executable from inside the .app
  let mut exec_cmd = Command::new(app_bundle_path.join("Contents/MacOS").join(exec_name));
  exec_cmd.stdout(os_pipe::dup_stdout().unwrap());
  exec_cmd.stderr(Stdio::piped());
  if options.mcp {
    exec_cmd.env("CTAURI_MCP_BRIDGE", "1");
    if let Some(port) = options.mcp_port {
      exec_cmd.env("CTAURI_MCP_PORT", port.to_string());
    }
  }
  exec_cmd.args(run_args);

  let child = SharedChild::spawn(&mut exec_cmd).map_err(|e| crate::Error::CommandFailed {
    command: exec_cmd.get_program().to_string_lossy().into_owned(),
    error: e,
  })?;

  let dev_child = Arc::new(child);
  let dev_child_stderr = dev_child.take_stderr().unwrap();
  let mut stderr = BufReader::new(dev_child_stderr);
  std::thread::spawn(move || {
    let mut buf = Vec::new();
    let mut io_stderr = std::io::stderr();
    loop {
      buf.clear();
      match tauri_utils::io::read_line(&mut stderr, &mut buf) {
        Ok(0) | Err(_) => break,
        Ok(_) => {
          let _ = io_stderr.write_all(&buf);
        }
      }
    }
  });

  let manually_killed_app = Arc::new(AtomicBool::default());
  let manually_killed_app_ = manually_killed_app.clone();
  let dev_child_ = dev_child.clone();
  std::thread::spawn(move || {
    let status = dev_child_.wait().expect("failed to run app");
    if status.success() {
      on_exit(status.code(), ExitReason::NormalExit);
    } else {
      on_exit(
        status.code(),
        if manually_killed_app_.load(Ordering::Relaxed) {
          ExitReason::TriggeredKill
        } else {
          ExitReason::NormalExit
        },
      );
    }
  });

  Ok(DevChild {
    manually_killed_app,
    dev_child,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn create_fake_cef_bundle(root: &Path, product: &str, exec: &str) -> PathBuf {
    let app = root.join(format!("{product}.app"));
    let contents = app.join("Contents");
    let frameworks = contents.join("Frameworks");
    std::fs::create_dir_all(contents.join("MacOS")).unwrap();
    std::fs::create_dir_all(frameworks.join(CEF_FRAMEWORK)).unwrap();
    std::fs::write(contents.join("Info.plist"), "<plist/>").unwrap();
    for suffix in CEF_HELPER_SUFFIXES {
      std::fs::create_dir_all(frameworks.join(format!("{exec} Helper{suffix}.app"))).unwrap();
    }
    app
  }

  #[test]
  fn reuses_bundle_when_cef_layout_and_marker_match() {
    let tmp = tempfile::tempdir().unwrap();
    let app = create_fake_cef_bundle(tmp.path(), "Bricks", "bricks-desktop");
    let marker_path = marker_path_for(tmp.path(), "bricks-desktop");
    let marker = DevBundleMarker {
      cef_path: "/cache/cef".into(),
      product_name: "Bricks".into(),
      identifier: "dev.bricks.desktop".into(),
      exec_name: "bricks-desktop".into(),
    };
    std::fs::write(&marker_path, serde_json::to_vec(&marker).unwrap()).unwrap();

    assert!(can_reuse_dev_bundle(&app, &marker_path, &marker));

    let changed_cef = DevBundleMarker {
      cef_path: "/cache/cef-new".into(),
      ..marker.clone()
    };
    assert!(!can_reuse_dev_bundle(&app, &marker_path, &changed_cef));

    std::fs::remove_dir_all(app.join("Contents/Frameworks/bricks-desktop Helper (GPU).app"))
      .unwrap();
    assert!(!can_reuse_dev_bundle(&app, &marker_path, &marker));
  }
}
