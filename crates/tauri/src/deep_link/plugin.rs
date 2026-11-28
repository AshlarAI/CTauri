// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use serde::Deserialize;
use tauri_utils::config::DeepLinkProtocol;
use url::Url;

use crate::{
  AppHandle, Manager, RunEvent, Runtime, command,
  plugin::{Builder, TauriPlugin},
};

use super::{DeepLink, DeepLinkExt, Result, extract_urls_from_args};

#[derive(Deserialize)]
#[serde(untagged)]
enum DesktopDeepLinks {
  One(DeepLinkProtocol),
  List(Vec<DeepLinkProtocol>),
}

fn configured_schemes<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
  let Some(desktop) = app
    .config()
    .plugins
    .0
    .get("deep-link")
    .and_then(|cfg| cfg.get("desktop"))
    .cloned()
  else {
    return Vec::new();
  };

  match serde_json::from_value::<DesktopDeepLinks>(desktop) {
    Ok(DesktopDeepLinks::One(protocol)) => protocol.schemes,
    Ok(DesktopDeepLinks::List(protocols)) => protocols
      .into_iter()
      .flat_map(|protocol| protocol.schemes)
      .collect(),
    Err(_) => Vec::new(),
  }
}

#[command(root = "crate")]
fn get_current<R: Runtime>(app: AppHandle<R>) -> Result<Option<Vec<Url>>> {
  app.deep_link().get_current()
}

#[command(root = "crate")]
fn register<R: Runtime>(app: AppHandle<R>, scheme: String) -> Result<()> {
  app.deep_link().register(&scheme)
}

#[command(root = "crate")]
fn is_registered<R: Runtime>(app: AppHandle<R>, scheme: String) -> Result<bool> {
  app.deep_link().is_registered(&scheme)
}

/// Initializes the built-in `deep-link` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("deep-link")
    .invoke_handler(crate::generate_handler![
      #![plugin(deep_link)]
      get_current,
      register,
      is_registered,
    ])
    .setup(|app, _api| {
      let deep_link = DeepLink::new(app.clone());
      let schemes = configured_schemes(app);
      let args: Vec<_> = app
        .try_state::<tauri_utils::Env>()
        .map(|env| env.args_os.iter().skip(1).cloned().collect())
        .unwrap_or_else(|| std::env::args_os().skip(1).collect());
      let initial_urls = extract_urls_from_args(&args, &schemes);
      if !initial_urls.is_empty() {
        deep_link.record_initial_urls(initial_urls);
      }

      app.manage(deep_link);
      Ok(())
    })
    .on_event(|app, event| {
      if let RunEvent::Opened { urls } = event
        && let Some(deep_link) = app.try_state::<DeepLink<R>>()
      {
        deep_link.handle_opened_urls(urls.clone());
      }
    })
    .build()
}
