// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use cef::{args::Args, *};

const IPC_MESSAGE_NAME: &str = "tauri:ipc";
const IPC_POST_MESSAGE_FUNCTION: &str = "postMessage";
const EXTRA_INFO_IPC_ENABLED_KEY: &str = "tauri_ipc_enabled";

fn ipc_disabled_browsers() -> &'static Mutex<HashSet<i32>> {
  static DISABLED: OnceLock<Mutex<HashSet<i32>>> = OnceLock::new();
  DISABLED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_ipc_origin_allowed(url_str: &str) -> bool {
  let Some((scheme, rest)) = url_str.split_once(':') else {
    return false;
  };
  let scheme = scheme.to_ascii_lowercase();
  match scheme.as_str() {
    "about" | "data" | "blob" | "javascript" | "file" | "ftp" | "ws" | "wss" => false,
    "http" | "https" => {
      let Some(after_slashes) = rest.strip_prefix("//") else {
        return false;
      };
      let authority = after_slashes
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
      let host_port = authority.rsplit('@').next().unwrap_or(authority);
      let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest
          .split(']')
          .next()
          .map(|h| format!("[{}]", h.to_ascii_lowercase()))
          .unwrap_or_default()
      } else {
        host_port
          .split(':')
          .next()
          .unwrap_or_default()
          .to_ascii_lowercase()
      };
      matches!(
        host.as_str(),
        "localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost"
      ) || host.ends_with(".localhost")
    }
    _ => {
      scheme.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && scheme
          .bytes()
          .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    }
  }
}

fn should_inject_ipc(browser_id: Option<i32>, is_main_frame: bool, url: &str) -> bool {
  if !is_main_frame {
    return false;
  }
  if let Some(id) = browser_id
    && ipc_disabled_browsers()
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .contains(&id)
  {
    return false;
  }
  is_ipc_origin_allowed(url)
}

wrap_v8_handler! {
  struct IpcPostMessageV8Handler;

  impl V8Handler {
    fn execute(
      &self,
      name: Option<&CefString>,
      _object: Option<&mut V8Value>,
      arguments: Option<&[Option<V8Value>]>,
      retval: Option<&mut Option<V8Value>>,
      exception: Option<&mut CefString>,
    ) -> std::os::raw::c_int {
      let Some(name) = name else {
        return 0;
      };
      if name.to_string() != IPC_POST_MESSAGE_FUNCTION {
        return 0;
      }

      let Some(message) = arguments
        .filter(|arguments| arguments.len() == 1)
        .and_then(|arguments| arguments[0].as_ref())
        .filter(|argument| argument.is_string() != 0)
      else {
        if let Some(exception) = exception {
          *exception = CefString::from("window.ipc.postMessage expects a string argument");
        }
        return 1;
      };

      let Some(context) = v8_context_get_current_context() else {
        return 1;
      };
      let Some(frame) = context.frame() else {
        return 1;
      };

      let body = CefString::from(&message.string_value()).to_string();
      let url = CefString::from(&frame.url()).to_string();
      let mut process_message = process_message_create(Some(&CefString::from(IPC_MESSAGE_NAME)));
      if let Some(args) = process_message.as_ref().and_then(ProcessMessage::argument_list) {
        args.set_string(0, Some(&CefString::from(url.as_str())));
        args.set_string(1, Some(&CefString::from(body.as_str())));
        frame.send_process_message(ProcessId::BROWSER, process_message.as_mut());
      }

      if let Some(retval) = retval {
        *retval = v8_value_create_undefined();
      }
      1
    }
  }
}

fn install_ipc_post_message(context: Option<&mut V8Context>) {
  let Some(window) = context.and_then(|context| context.global()) else {
    return;
  };

  let attributes = sys::cef_v8_propertyattribute_t(
    [
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_READONLY,
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_DONTENUM,
      sys::cef_v8_propertyattribute_t::V8_PROPERTY_ATTRIBUTE_DONTDELETE,
    ]
    .into_iter()
    .fold(0, |acc, attr| acc | attr.0),
  )
  .into();

  let Some(mut ipc) = v8_value_create_object(None, None) else {
    return;
  };
  let mut handler = IpcPostMessageV8Handler::new();
  let post_message_name = CefString::from(IPC_POST_MESSAGE_FUNCTION);
  let Some(mut post_message) =
    v8_value_create_function(Some(&post_message_name), Some(&mut handler))
  else {
    return;
  };

  ipc.set_value_bykey(
    Some(&post_message_name),
    Some(&mut post_message),
    attributes,
  );
  window.set_value_bykey(Some(&CefString::from("ipc")), Some(&mut ipc), attributes);
}

wrap_render_process_handler! {
  struct TauriRenderProcessHandler;

  impl RenderProcessHandler {
    fn on_browser_created(
      &self,
      browser: Option<&mut Browser>,
      extra_info: Option<&mut DictionaryValue>,
    ) {
      let Some(browser) = browser else {
        return;
      };
      let key = CefString::from(EXTRA_INFO_IPC_ENABLED_KEY);
      let disabled = extra_info
        .as_ref()
        .is_some_and(|dict| dict.has_key(Some(&key)) != 0 && dict.bool(Some(&key)) == 0);
      let mut set = ipc_disabled_browsers()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
      if disabled {
        set.insert(browser.identifier());
      } else {
        set.remove(&browser.identifier());
      }
    }

    fn on_browser_destroyed(&self, browser: Option<&mut Browser>) {
      if let Some(browser) = browser {
        ipc_disabled_browsers()
          .lock()
          .unwrap_or_else(|e| e.into_inner())
          .remove(&browser.identifier());
      }
    }

    fn on_context_created(
      &self,
      browser: Option<&mut Browser>,
      frame: Option<&mut Frame>,
      context: Option<&mut V8Context>,
    ) {
      let Some(frame) = frame else {
        return;
      };
      let url = CefString::from(&frame.url()).to_string();
      let browser_id = browser.map(|b| b.identifier());
      if !should_inject_ipc(browser_id, frame.is_main() != 0, &url) {
        return;
      }
      install_ipc_post_message(context);
    }
  }
}

wrap_app! {
  struct TauriRenderApp;

  impl App {
    fn render_process_handler(&self) -> Option<RenderProcessHandler> {
      Some(TauriRenderProcessHandler::new())
    }
  }
}

/// Where the browser process says CEF was loaded from
#[cfg(target_os = "macos")]
const CEF_LIBRARY_PATH_ENV: &str = "TAURI_CEF_LIBRARY_PATH";

/// The framework named by that variable — the binary, or the `.framework`
/// directory holding it — or `None` for the bundle-relative location.
#[cfg(target_os = "macos")]
fn cef_framework_from_env() -> Option<std::path::PathBuf> {
  const FRAMEWORK_BINARY: &str = "Chromium Embedded Framework";

  let path = std::path::PathBuf::from(std::env::var_os(CEF_LIBRARY_PATH_ENV)?);
  Some(match path.extension() {
    Some(ext) if ext == "framework" => path.join(FRAMEWORK_BINARY),
    _ => path,
  })
}

/// Switch the browser process uses to pass its CEF API version to child processes.
///
/// Mirrors `API_VERSION_SWITCH` in `tauri-runtime-cef`, which appends it. This crate
/// is built from standalone source and cannot depend on that one, so keep both in sync.
const API_VERSION_SWITCH: &str = "tauri-cef-api-version";

/// The CEF API version the browser process passed to this child process.
///
/// `None` if this is not a child process (no `--type=` switch), if no version was
/// passed, or if the value is not a number. The last occurrence wins.
///
/// Must not call CEF: nothing may be called before the version is declared.
fn child_process_api_version<I>(args: I) -> Option<i32>
where
  I: IntoIterator<Item = std::ffi::OsString>,
{
  let prefix = format!("--{API_VERSION_SWITCH}=");
  let mut is_child_process = false;
  let mut version = None;
  // Non-Unicode arguments are skipped; `std::env::args` would panic on them.
  for arg in args {
    let Some(arg) = arg.to_str() else {
      continue;
    };
    if arg.starts_with("--type=") {
      is_child_process = true;
    } else if let Some(value) = arg.strip_prefix(&prefix) {
      version = value.parse().ok();
    }
  }
  version.filter(|_| is_child_process)
}

fn main() {
  let args = Args::new();

  #[cfg(target_os = "macos")]
  let cef_framework = cef_framework_from_env();

  // A framework outside the app bundle is out of the sandbox's reach, so
  // the browser process launched this one with `--no-sandbox` and entering
  // the sandbox here would only make the load below fail.
  #[cfg(all(target_os = "macos", feature = "sandbox"))]
  let _sandbox = cef_framework.is_none().then(|| {
    let mut sandbox = cef::sandbox::Sandbox::new();
    sandbox.initialize(args.as_main_args());
    sandbox
  });

  #[cfg(target_os = "macos")]
  match &cef_framework {
    // `load_library` directly: `LibraryLoader` only ever resolves the
    // bundle-relative location, and this framework is somewhere else.
    Some(path) => {
      use std::os::unix::ffi::OsStrExt;

      let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .unwrap_or_else(|_| panic!("CEF path is not a valid C string: {}", path.display()));
      if unsafe { load_library(Some(&*c_path.as_ptr().cast())) } != 1 {
        panic!("failed to load CEF from {}", path.display());
      }
    }
    None => {
      let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), true);
      assert!(loader.load(), "failed to load CEF from the app bundle");
      // CEF's threads outlive every scope here and unloading is only safe
      // after `cef::shutdown`, so the loader (which unloads on drop) is
      // deliberately leaked.
      std::mem::forget(loader);
    }
  }

  // Declare the version the browser process passed, if any.
  let version = child_process_api_version(std::env::args_os()).unwrap_or(sys::CEF_API_VERSION_LAST);
  // `cef_api_hash` returns NULL if the loaded libcef does not support the version, and
  // the next CEF call would crash.
  if api_hash(version, 0).is_null() {
    panic!("the loaded CEF library does not support CEF API version {version}");
  }
  let mut app = TauriRenderApp::new();
  execute_process(
    Some(args.as_main_args()),
    Some(&mut app),
    std::ptr::null_mut(),
  );
}

#[cfg(test)]
mod tests {
  use super::{
    API_VERSION_SWITCH, child_process_api_version, ipc_disabled_browsers, is_ipc_origin_allowed,
    should_inject_ipc,
  };

  fn version(args: &[&str]) -> Option<i32> {
    child_process_api_version(args.iter().map(std::ffi::OsString::from))
  }

  #[test]
  fn reads_the_version_the_browser_process_passed() {
    let arg = format!("--{API_VERSION_SWITCH}=15101");
    assert_eq!(version(&["app", "--type=renderer", &arg]), Some(15101));
    assert_eq!(version(&["app", &arg, "--type=gpu-process"]), Some(15101));
  }

  #[test]
  fn absent_or_garbage_means_the_default() {
    assert_eq!(version(&["app", "--type=renderer"]), None);
    assert_eq!(
      version(&["app", "--type=renderer", "--tauri-cef-api-version=latest"]),
      None
    );
  }

  #[test]
  fn a_browser_process_ignores_the_switch() {
    assert_eq!(version(&["app", "--tauri-cef-api-version=15101"]), None);
  }

  #[test]
  fn ipc_origin_policy_allows_app_and_dev_origins() {
    assert!(is_ipc_origin_allowed("tauri://localhost/index.html"));
    assert!(is_ipc_origin_allowed("http://tauri.localhost/"));
    assert!(is_ipc_origin_allowed("https://tauri.localhost/app"));
    assert!(is_ipc_origin_allowed("http://localhost:1420/"));
    assert!(is_ipc_origin_allowed("http://127.0.0.1:1420/"));
    assert!(is_ipc_origin_allowed("http://[::1]:1420/"));
    assert!(is_ipc_origin_allowed("http://app.localhost:8080/"));
  }

  #[test]
  fn ipc_origin_policy_blocks_sandboxed_external_and_malformed_origins() {
    assert!(!is_ipc_origin_allowed(""));
    assert!(!is_ipc_origin_allowed("about:srcdoc"));
    assert!(!is_ipc_origin_allowed("about:blank"));
    assert!(!is_ipc_origin_allowed("data:text/html,<h1>x</h1>"));
    assert!(!is_ipc_origin_allowed("blob:https://example.com/123"));
    assert!(!is_ipc_origin_allowed("javascript:alert(1)"));
    assert!(!is_ipc_origin_allowed("file:///etc/passwd"));
    assert!(!is_ipc_origin_allowed("https://example.com/"));
    assert!(!is_ipc_origin_allowed("http://evil.example/"));
    assert!(!is_ipc_origin_allowed("http://evil.example\\@localhost/"));
    assert!(!is_ipc_origin_allowed("not a scheme:foo"));
  }

  #[test]
  fn ipc_disabled_browser_blocks_localhost_and_custom_scheme_injection() {
    let browser_id = 919191;
    let other_browser_id = 919192;
    ipc_disabled_browsers().lock().unwrap().insert(browser_id);
    assert!(!should_inject_ipc(
      Some(browser_id),
      true,
      "http://localhost:1420/"
    ));
    assert!(!should_inject_ipc(
      Some(browser_id),
      true,
      "http://127.0.0.1:3000/"
    ));
    assert!(!should_inject_ipc(
      Some(browser_id),
      true,
      "tauri://localhost/index.html"
    ));
    assert!(should_inject_ipc(
      Some(other_browser_id),
      true,
      "http://localhost:1420/"
    ));
    ipc_disabled_browsers().lock().unwrap().remove(&browser_id);
    assert!(should_inject_ipc(
      Some(browser_id),
      true,
      "http://localhost:1420/"
    ));
    assert!(!should_inject_ipc(
      Some(browser_id),
      false,
      "http://localhost:1420/"
    ));
  }
}
