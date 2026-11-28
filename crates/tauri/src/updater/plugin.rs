// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Built-in IPC plugin commands and setup for the native updater.

use std::{str::FromStr, time::Duration};

use http::{HeaderMap, HeaderName, HeaderValue};
use serde::Serialize;
use url::Url;

use crate::{
  Manager, Resource, ResourceId, Runtime, Webview, command,
  ipc::Channel,
  plugin::{Builder, TauriPlugin},
};

use super::{Error, Result, Update, UpdaterExt};

/// Streaming download progress events delivered over a [`Channel`].
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
  /// Emitted once before the first downloaded chunk arrives.
  #[serde(rename_all = "camelCase")]
  Started {
    /// Total response size in bytes if known from `Content-Length`.
    content_length: Option<u64>,
  },
  /// Emitted for each downloaded chunk.
  #[serde(rename_all = "camelCase")]
  Progress {
    /// Number of bytes received in this chunk.
    chunk_length: usize,
  },
  /// Emitted after the full payload has been downloaded.
  Finished,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateMetadata {
  rid: ResourceId,
  current_version: String,
  version: String,
  date: Option<String>,
  body: Option<String>,
  raw_json: serde_json::Value,
}

struct DownloadedBytes(Vec<u8>);
impl Resource for DownloadedBytes {}

fn parse_headers(headers: Vec<(String, String)>) -> Result<HeaderMap> {
  let mut map = HeaderMap::new();
  for (key, value) in headers {
    map.append(HeaderName::from_str(&key)?, HeaderValue::from_str(&value)?);
  }
  Ok(map)
}

#[command(root = "crate")]
async fn check<R: Runtime>(
  webview: Webview<R>,
  headers: Option<Vec<(String, String)>>,
  timeout: Option<u64>,
  proxy: Option<String>,
  target: Option<String>,
) -> Result<Option<UpdateMetadata>> {
  let mut builder = webview.updater_builder();
  if let Some(headers) = headers {
    for (key, value) in headers {
      builder = builder.header(key, value)?;
    }
  }
  if let Some(timeout_ms) = timeout {
    builder = builder.timeout(Duration::from_millis(timeout_ms));
  }
  if let Some(proxy) = proxy {
    builder = builder.proxy(Url::parse(&proxy)?);
  }
  if let Some(target) = target {
    builder = builder.target(target);
  }

  let updater = builder.build()?;
  let Some(update) = updater.check().await? else {
    return Ok(None);
  };

  let date = match update.date {
    Some(dt) => Some(
      dt.format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| Error::FormatDate)?,
    ),
    None => None,
  };

  let metadata = UpdateMetadata {
    current_version: update.current_version.clone(),
    version: update.version.clone(),
    date,
    body: update.body.clone(),
    raw_json: update.raw_json.clone(),
    rid: webview.resources_table().add(update),
  };

  Ok(Some(metadata))
}

#[command(root = "crate")]
async fn download<R: Runtime>(
  webview: Webview<R>,
  rid: ResourceId,
  on_event: Channel<DownloadEvent>,
  headers: Option<Vec<(String, String)>>,
  timeout: Option<u64>,
) -> Result<ResourceId> {
  let mut update = (*webview
    .resources_table()
    .get::<Update>(rid)
    .map_err(Error::Tauri)?)
    .clone();

  if let Some(headers) = headers {
    update.headers = parse_headers(headers)?;
  }
  if let Some(timeout_ms) = timeout {
    update.timeout = Some(Duration::from_millis(timeout_ms));
  }

  let mut first_chunk = true;
  let bytes = update
    .download(
      |chunk_length, content_length| {
        if first_chunk {
          first_chunk = false;
          let _ = on_event.send(DownloadEvent::Started { content_length });
        }
        let _ = on_event.send(DownloadEvent::Progress { chunk_length });
      },
      || {
        let _ = on_event.send(DownloadEvent::Finished);
      },
    )
    .await?;

  Ok(webview.resources_table().add(DownloadedBytes(bytes)))
}

#[command(root = "crate")]
async fn install<R: Runtime>(
  webview: Webview<R>,
  update_rid: ResourceId,
  bytes_rid: ResourceId,
  restart_after_install: Option<bool>,
) -> Result<()> {
  let (mut update, downloaded) = {
    let resources = webview.resources_table();
    let update = (*resources.get::<Update>(update_rid).map_err(Error::Tauri)?).clone();
    let downloaded = resources
      .get::<DownloadedBytes>(bytes_rid)
      .map_err(Error::Tauri)?;
    (update, downloaded)
  };

  if let Some(restart_after_install) = restart_after_install {
    update = update.restart_after_install(restart_after_install);
  }

  let install_res =
    crate::async_runtime::spawn_blocking(move || update.install(&downloaded.0))
      .await
      .map_err(|err| Error::Tauri(err.into()))?;

  let _ = webview.resources_table().close(bytes_rid);
  install_res
}

#[command(root = "crate")]
async fn download_and_install<R: Runtime>(
  webview: Webview<R>,
  rid: ResourceId,
  on_event: Channel<DownloadEvent>,
  headers: Option<Vec<(String, String)>>,
  timeout: Option<u64>,
  restart_after_install: Option<bool>,
) -> Result<()> {
  let mut update = (*webview
    .resources_table()
    .get::<Update>(rid)
    .map_err(Error::Tauri)?)
    .clone();

  if let Some(headers) = headers {
    update.headers = parse_headers(headers)?;
  }
  if let Some(timeout_ms) = timeout {
    update.timeout = Some(Duration::from_millis(timeout_ms));
  }
  if let Some(restart_after_install) = restart_after_install {
    update = update.restart_after_install(restart_after_install);
  }

  let mut first_chunk = true;
  let bytes = update
    .download(
      |chunk_length, content_length| {
        if first_chunk {
          first_chunk = false;
          let _ = on_event.send(DownloadEvent::Started { content_length });
        }
        let _ = on_event.send(DownloadEvent::Progress { chunk_length });
      },
      || {
        let _ = on_event.send(DownloadEvent::Finished);
      },
    )
    .await?;

  crate::async_runtime::spawn_blocking(move || update.install_verified(&bytes))
    .await
    .map_err(|err| Error::Tauri(err.into()))?
}

/// Initializes the built-in `updater` plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
  Builder::new("updater")
    .invoke_handler(crate::generate_handler![
      #![plugin(updater)]
      check,
      download,
      install,
      download_and_install,
    ])
    .build()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn download_event_serializes_with_expected_tag_and_camel_case_fields() {
    let started = serde_json::to_value(DownloadEvent::Started {
      content_length: Some(4096),
    })
    .unwrap();
    assert_eq!(
      started,
      serde_json::json!({
        "event": "Started",
        "data": { "contentLength": 4096 }
      })
    );

    let progress = serde_json::to_value(DownloadEvent::Progress { chunk_length: 512 }).unwrap();
    assert_eq!(
      progress,
      serde_json::json!({
        "event": "Progress",
        "data": { "chunkLength": 512 }
      })
    );

    let finished = serde_json::to_value(DownloadEvent::Finished).unwrap();
    assert_eq!(finished, serde_json::json!({ "event": "Finished" }));
  }

  #[test]
  fn parse_headers_accepts_valid_pairs() {
    let map = parse_headers(vec![
      ("Authorization".into(), "Bearer token".into()),
      ("X-Custom".into(), "value".into()),
    ])
    .unwrap();
    assert_eq!(map.get("authorization").unwrap(), "Bearer token");
    assert_eq!(map.get("x-custom").unwrap(), "value");
  }
}
