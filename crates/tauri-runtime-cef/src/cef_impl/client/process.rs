// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::sync::{
  Arc,
  atomic::{AtomicBool, Ordering},
};

use cef::*;
use tauri_runtime::UserEvent;

use crate::runtime::{Message, RuntimeContext};

wrap_browser_process_handler! {
  pub(crate) struct TauriCefBrowserProcessHandler<T: UserEvent> {
    context: RuntimeContext<T>,
    context_initialized: Arc<AtomicBool>,
    deep_link_schemes: Vec<String>,
    // The `Cef::cef_api_version` override, if set.
    api_version: Option<i32>,
  }

  impl BrowserProcessHandler {
    fn on_context_initialized(&self) {
      self.context_initialized.store(true, Ordering::SeqCst);
      self.context.wake_event_loop();
    }

    fn on_schedule_message_pump_work(&self, delay_ms: i64) {
      self.context.cef_pump.on_schedule_message_pump_work(delay_ms);
      self.context.wake_event_loop();
    }

    fn on_before_child_process_launch(&self, command_line: Option<&mut CommandLine>) {
      // Pass an overridden CEF API version to the child on its command line.
      // See `API_VERSION_SWITCH`.
      if let Some(command_line) = command_line
        && let Some(version) = self.api_version
      {
        command_line.append_switch_with_value(
          Some(&CefString::from(crate::runtime::API_VERSION_SWITCH)),
          Some(&CefString::from(version.to_string().as_str())),
        );
      }
    }

    fn on_already_running_app_relaunch(
      &self,
      command_line: Option<&mut CommandLine>,
      current_directory: Option<&CefString>,
    ) -> std::os::raw::c_int {
      let Some(command_line) = command_line else {
        return 0;
      };
      let mut list = CefStringList::new();
      command_line.arguments(Some(&mut list));
      let args: Vec<String> = list.into_iter().collect();
      let cwd = current_directory
        .map(ToString::to_string)
        .unwrap_or_default();

      let opened_urls: Vec<url::Url> = args
        .iter()
        .filter_map(|arg| url::Url::parse(arg).ok())
        .filter(|url| self.deep_link_schemes.iter().any(|s| s == url.scheme()))
        .collect();
      if !opened_urls.is_empty() {
        let _ = self.context.send_message(Message::Opened(opened_urls));
      }

      let _ = self
        .context
        .send_message(Message::Relaunch { args, cwd });
      1
    }
  }
}
