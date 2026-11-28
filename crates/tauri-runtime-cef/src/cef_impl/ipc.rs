// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use cef::*;
use tauri_runtime::{UserEvent, webview::DetachedWebview};

use crate::{
  cef_impl::client::TauriCefBrowserClient, runtime::CefRuntime, webview::CefWebviewDispatcher,
};

const IPC_MESSAGE_NAME: &str = "tauri:ipc";
const IPC_POST_MESSAGE_FUNCTION: &str = "postMessage";

pub(crate) type IpcHandler<T> =
  dyn Fn(DetachedWebview<T, CefRuntime<T>>, http::Request<String>) + Send;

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
      if let Some(args) = process_message
        .as_ref()
        .and_then(ProcessMessage::argument_list)
      {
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

/// Returns `true` if `url_str` is an origin allowed to access Tauri's IPC bridge.
///
/// Blocks sandboxed documents (`about:srcdoc`, `about:blank`, `data:`, `blob:`, `javascript:`,
/// `file:`) and external web origins so untrusted iframes or third-party pages cannot invoke
/// Tauri commands.
pub(crate) fn is_ipc_origin_allowed(url_str: &str) -> bool {
  let Ok(url) = url::Url::parse(url_str) else {
    return false;
  };
  match url.scheme() {
    "about" | "data" | "blob" | "javascript" | "file" | "ftp" | "ws" | "wss" => false,
    "http" | "https" => matches!(
      url.host_str(),
      Some("localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost")
    ) || url
      .host_str()
      .is_some_and(|h| h.ends_with(".localhost")),
    // Custom app protocols (e.g. `tauri://localhost/...`)
    _ => true,
  }
}

wrap_render_process_handler! {
  pub struct TauriRenderProcessHandler;

  impl RenderProcessHandler {
    fn on_context_created(
      &self,
      _browser: Option<&mut Browser>,
      frame: Option<&mut Frame>,
      context: Option<&mut V8Context>,
    ) {
      let Some(frame) = frame else {
        return;
      };
      if frame.is_main() == 0 {
        return;
      }
      let url = CefString::from(&frame.url()).to_string();
      if !is_ipc_origin_allowed(&url) {
        return;
      }
      install_ipc_post_message(context);
    }
  }
}

pub(crate) fn on_process_message_received<T: UserEvent>(
  client: &TauriCefBrowserClient<T>,
  frame: Option<&mut Frame>,
  source_process: ProcessId,
  message: Option<&mut ProcessMessage>,
) -> std::os::raw::c_int {
  if source_process != ProcessId::RENDERER {
    return 0;
  }
  let Some(message) = message else {
    return 0;
  };
  if CefString::from(&message.name()).to_string() != IPC_MESSAGE_NAME {
    return 0;
  }
  let Some(handler) = client.handlers.ipc_handler.as_ref() else {
    return 1;
  };
  let Some(frame) = frame else {
    log::warn!("rejected IPC message with no associated frame");
    return 1;
  };
  if frame.is_main() == 0 {
    log::warn!("rejected IPC message from non-main frame");
    return 1;
  }

  // Always use the browser-side frame URL as the authoritative origin rather than
  // trusting the renderer-supplied argument.
  let url = CefString::from(&frame.url()).to_string();
  if !is_ipc_origin_allowed(&url) {
    log::warn!("rejected IPC message from untrusted origin: {url}");
    return 1;
  }

  let Some(args) = message.argument_list() else {
    return 1;
  };
  let body = CefString::from(&args.string(1)).to_string();

  if let Ok(request) = http::Request::builder().uri(url).body(body) {
    handler(
      DetachedWebview {
        label: client.label.clone(),
        dispatcher: CefWebviewDispatcher {
          window_id: Arc::new(Mutex::new(client.window_id)),
          webview_id: client.webview_id,
          context: client.context.clone(),
        },
      },
      request,
    );
  }
  1
}

#[cfg(test)]
mod tests {
  use super::is_ipc_origin_allowed;

  #[test]
  fn ipc_origin_policy_allows_app_and_dev_origins() {
    assert!(is_ipc_origin_allowed("tauri://localhost/index.html"));
    assert!(is_ipc_origin_allowed("http://tauri.localhost/"));
    assert!(is_ipc_origin_allowed("https://tauri.localhost/app"));
    assert!(is_ipc_origin_allowed("http://localhost:1420/"));
    assert!(is_ipc_origin_allowed("http://127.0.0.1:1420/"));
    assert!(is_ipc_origin_allowed("http://[::1]:1420/"));
  }

  #[test]
  fn ipc_origin_policy_blocks_sandboxed_and_external_origins() {
    assert!(!is_ipc_origin_allowed(""));
    assert!(!is_ipc_origin_allowed("about:srcdoc"));
    assert!(!is_ipc_origin_allowed("about:blank"));
    assert!(!is_ipc_origin_allowed("data:text/html,<h1>x</h1>"));
    assert!(!is_ipc_origin_allowed("blob:https://example.com/123"));
    assert!(!is_ipc_origin_allowed("file:///etc/passwd"));
    assert!(!is_ipc_origin_allowed("https://example.com/"));
    assert!(!is_ipc_origin_allowed("http://evil.example/"));
  }
}
