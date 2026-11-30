// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
  fs,
  path::{Path, PathBuf},
};

use crate::{
  Settings,
  bundle::windows::sign::try_sign,
  error::{Context, ErrorExt, bail},
};

/// Staged CEF Windows sandbox files ready to be packaged into an installer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CefWindowsSandboxPayload {
  /// The application product name (`<ProductName>`).
  pub product_name: String,
  /// Path to the staged `<ProductName>.exe` (copied from `bootstrap.exe`).
  pub exe_path: PathBuf,
  /// Path to the staged `<ProductName>.dll` (copied from the Cargo `cdylib`).
  pub dll_path: PathBuf,
  /// Path to the staged `<ProductName>.exe.manifest` XML file.
  pub manifest_path: PathBuf,
}

/// Returns the standard Windows side-by-side application manifest for Chromium/CEF
/// `bootstrap.exe` hosts (`<ProductName>.exe.manifest`).
pub fn windows_sandbox_manifest_xml() -> &'static str {
  r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 -->
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <!-- Windows 8.1 -->
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <!-- Windows 8 -->
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <!-- Windows 7 -->
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/PM</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#
}

/// Stages `<ProductName>.exe` (copied from `cef_path/bootstrap.exe`), `<ProductName>.dll`
/// (copied from `cdylib_path`), and `<ProductName>.exe.manifest` into `output_dir`.
///
/// `bootstrap.exe` is intentionally copied verbatim without `rcedit` or other PE resource
/// mutation: `tauri-bundler` does not bundle `rcedit`, and mutating CEF's prebuilt sandbox
/// broker binary risks invalidating its PE layout or breaking `windows_sandbox_info`
/// initialization. Instead, application icons in `windowsSandbox` mode are served from
/// `<ProductName>.dll` (which carries the `tauri-build` icon resource at index `0` /
/// `WINDOWS_APP_ICON_RESOURCE_ID`) for NSIS shortcuts, registry `DisplayIcon`/`DefaultIcon`,
/// and runtime window icon loading (`default_window_icon_from_app_icon_resource`).
pub fn prepare_cef_windows_sandbox_payload(
  cef_path: &Path,
  cdylib_path: &Path,
  output_dir: &Path,
  product_name: &str,
) -> crate::Result<CefWindowsSandboxPayload> {
  if product_name.trim().is_empty() {
    bail!("product name cannot be empty when preparing CEF Windows sandbox payload");
  }

  let bootstrap_src = cef_path.join("bootstrap.exe");
  if !bootstrap_src.is_file() {
    bail!(
      "CEF Windows sandbox bootstrapper not found at {}",
      bootstrap_src.display()
    );
  }

  if !cdylib_path.is_file() {
    bail!(
      "CEF Windows sandbox cdylib not found at {}",
      cdylib_path.display()
    );
  }

  fs::create_dir_all(output_dir).fs_context(
    "failed to create CEF Windows sandbox staging directory",
    output_dir,
  )?;

  let exe_path = output_dir.join(format!("{product_name}.exe"));
  let dll_path = output_dir.join(format!("{product_name}.dll"));
  let manifest_path = output_dir.join(format!("{product_name}.exe.manifest"));

  fs::copy(&bootstrap_src, &exe_path).fs_context(
    "failed to copy CEF bootstrap.exe for Windows sandbox",
    &bootstrap_src,
  )?;
  fs::copy(cdylib_path, &dll_path).fs_context(
    "failed to copy application cdylib for CEF Windows sandbox",
    cdylib_path,
  )?;
  fs::write(&manifest_path, windows_sandbox_manifest_xml()).fs_context(
    "failed to write CEF Windows sandbox application manifest",
    &manifest_path,
  )?;

  Ok(CefWindowsSandboxPayload {
    product_name: product_name.to_string(),
    exe_path,
    dll_path,
    manifest_path,
  })
}

/// Prepares and optionally signs the CEF Windows sandbox payload when `cef_windows_sandbox`
/// is enabled in `settings`. Returns `Ok(None)` when disabled.
pub fn prepare_cef_windows_sandbox_for_settings(
  settings: &Settings,
) -> crate::Result<Option<CefWindowsSandboxPayload>> {
  if !settings.windows().cef_windows_sandbox {
    return Ok(None);
  }

  let cef_path = settings
    .webview_runtime()
    .cef_distribution()
    .context("CEF Windows sandbox packaging requires an embedded CEF distribution (`bundle > cef > embed = true`)")?;
  let cdylib_path = settings
    .windows()
    .cef_cdylib_path
    .as_deref()
    .context("CEF Windows sandbox packaging requires a compiled `cdylib` (.dll) path")?;

  let staging_dir =
    dunce::simplified(&settings.project_out_directory().join("cef-windows-sandbox")).to_path_buf();
  let payload =
    prepare_cef_windows_sandbox_payload(cef_path, cdylib_path, &staging_dir, settings.product_name())?;

  if settings.windows().can_sign() {
    try_sign(&payload.exe_path, settings)?;
    try_sign(&payload.dll_path, settings)?;
  }

  Ok(Some(payload))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{BundleBinary, BundleSettings, PackageSettings, SettingsBuilder, WebviewRuntime, WindowsSettings};

  #[test]
  fn prepares_sandbox_payload_happy_path() {
    let temp = tempfile::tempdir().unwrap();
    let cef_dir = temp.path().join("cef");
    let build_dir = temp.path().join("target");
    let out_dir = temp.path().join("staging");
    fs::create_dir_all(&cef_dir).unwrap();
    fs::create_dir_all(&build_dir).unwrap();

    let bootstrap_bytes = b"MZ-cef-bootstrap-binary";
    let dll_bytes = b"MZ-cdylib-binary";
    fs::write(cef_dir.join("bootstrap.exe"), bootstrap_bytes).unwrap();
    let cdylib_path = build_dir.join("bricks_desktop_lib.dll");
    fs::write(&cdylib_path, dll_bytes).unwrap();

    let payload =
      prepare_cef_windows_sandbox_payload(&cef_dir, &cdylib_path, &out_dir, "Bricks").unwrap();

    assert_eq!(payload.product_name, "Bricks");
    assert_eq!(payload.exe_path, out_dir.join("Bricks.exe"));
    assert_eq!(payload.dll_path, out_dir.join("Bricks.dll"));
    assert_eq!(payload.manifest_path, out_dir.join("Bricks.exe.manifest"));

    assert_eq!(fs::read(&payload.exe_path).unwrap(), bootstrap_bytes);
    assert_eq!(fs::read(&payload.dll_path).unwrap(), dll_bytes);

    let manifest = fs::read_to_string(&payload.manifest_path).unwrap();
    assert!(manifest.contains(r#"xmlns="urn:schemas-microsoft-com:asm.v1""#));
    assert!(manifest.contains(r#"Microsoft.Windows.Common-Controls"#));
    assert!(manifest.contains(r#"level="asInvoker""#));
    assert!(manifest.contains(r#"{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"#));
    assert!(manifest.contains(r#"PerMonitorV2"#));
  }

  #[test]
  fn fails_when_bootstrap_exe_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let cef_dir = temp.path().join("cef");
    let out_dir = temp.path().join("staging");
    fs::create_dir_all(&cef_dir).unwrap();

    let cdylib_path = temp.path().join("app_lib.dll");
    fs::write(&cdylib_path, b"dll").unwrap();

    let err = prepare_cef_windows_sandbox_payload(&cef_dir, &cdylib_path, &out_dir, "Bricks")
      .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("bootstrap.exe"), "unexpected error: {msg}");
  }

  #[test]
  fn fails_when_cdylib_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let cef_dir = temp.path().join("cef");
    let out_dir = temp.path().join("staging");
    fs::create_dir_all(&cef_dir).unwrap();
    fs::write(cef_dir.join("bootstrap.exe"), b"bootstrap").unwrap();

    let missing_dll = temp.path().join("missing_lib.dll");
    let err = prepare_cef_windows_sandbox_payload(&cef_dir, &missing_dll, &out_dir, "Bricks")
      .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("missing_lib.dll"), "unexpected error: {msg}");
  }

  #[test]
  fn settings_wrapper_skips_when_disabled_and_signs_nothing_when_no_sign() {
    let temp = tempfile::tempdir().unwrap();
    let cef_dir = temp.path().join("cef");
    let project_out = temp.path().join("out");
    fs::create_dir_all(&cef_dir).unwrap();
    fs::create_dir_all(&project_out).unwrap();
    fs::write(cef_dir.join("bootstrap.exe"), b"bootstrap").unwrap();
    let cdylib_path = project_out.join("bricks_desktop_lib.dll");
    fs::write(&cdylib_path, b"dll").unwrap();

    let package_settings = PackageSettings {
      product_name: "Bricks".into(),
      version: "1.0.0".into(),
      description: String::new(),
      homepage: None,
      authors: None,
      default_run: None,
    };

    let disabled_settings = SettingsBuilder::new()
      .package_settings(package_settings.clone())
      .bundle_settings(BundleSettings {
        webview_runtime: WebviewRuntime::Cef {
          distribution: Some(cef_dir.clone()),
          helper: None,
        },
        ..Default::default()
      })
      .binaries(vec![BundleBinary::new("bricks".into(), true)])
      .project_out_directory(&project_out)
      .target("x86_64-pc-windows-msvc".into())
      .build()
      .unwrap();
    assert!(prepare_cef_windows_sandbox_for_settings(&disabled_settings).unwrap().is_none());

    let enabled_settings = SettingsBuilder::new()
      .package_settings(package_settings)
      .bundle_settings(BundleSettings {
        webview_runtime: WebviewRuntime::Cef {
          distribution: Some(cef_dir),
          helper: None,
        },
        windows: WindowsSettings {
          cef_windows_sandbox: true,
          cef_cdylib_path: Some(cdylib_path),
          ..Default::default()
        },
        ..Default::default()
      })
      .binaries(vec![BundleBinary::new("bricks".into(), true)])
      .project_out_directory(&project_out)
      .target("x86_64-pc-windows-msvc".into())
      .build()
      .unwrap();

    let payload = prepare_cef_windows_sandbox_for_settings(&enabled_settings)
      .unwrap()
      .expect("payload should be prepared when windows sandbox is enabled");
    assert!(payload.exe_path.is_file());
    assert!(payload.dll_path.is_file());
    assert!(payload.manifest_path.is_file());
  }
}
