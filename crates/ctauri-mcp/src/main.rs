// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Standalone stdio JSON-RPC 2.0 MCP server (`ctauri-mcp`) for CTauri + CEF.

mod catalog;
mod cdp_proxy;
mod doctor;

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde_json::{Value, json};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

fn main() {
  let stdin = io::stdin();
  let stdout = io::stdout();
  let mut out = io::BufWriter::new(stdout.lock());

  for line in stdin.lock().lines() {
    let Ok(line) = line else {
      break;
    };
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }
    if let Some(response) = handle_json_rpc_line(trimmed) {
      if let Ok(serialized) = serde_json::to_string(&response) {
        let _ = writeln!(out, "{serialized}");
        let _ = out.flush();
      }
    }
  }
}

/// Processes a single line-delimited JSON-RPC 2.0 message.
///
/// Returns `None` for valid notifications (messages omitting `id`).
pub(crate) fn handle_json_rpc_line(line: &str) -> Option<Value> {
  let req: Value = match serde_json::from_str(line) {
    Ok(val) => val,
    Err(err) => {
      return Some(json_rpc_error(
        Value::Null,
        -32700,
        &format!("Parse error: {err}"),
      ));
    }
  };

  let Some(obj) = req.as_object() else {
    return Some(json_rpc_error(
      Value::Null,
      -32600,
      "Invalid Request: expected JSON object",
    ));
  };

  let id = obj.get("id").cloned();

  if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
    return Some(json_rpc_error(
      id.unwrap_or(Value::Null),
      -32600,
      "Invalid Request: jsonrpc must be \"2.0\"",
    ));
  }

  let Some(method) = obj.get("method").and_then(Value::as_str) else {
    return Some(json_rpc_error(
      id.unwrap_or(Value::Null),
      -32600,
      "Invalid Request: missing string method",
    ));
  };

  // JSON-RPC 2.0 notifications omit `id`.
  let Some(id) = id else {
    return None;
  };

  let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

  match method {
    "initialize" => Some(json_rpc_result(
      id,
      json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "capabilities": {
          "tools": {
            "listChanged": false
          },
          "resources": {
            "listChanged": false,
            "subscribe": false
          }
        },
        "serverInfo": {
          "name": "ctauri-mcp",
          "version": env!("CARGO_PKG_VERSION")
        }
      }),
    )),
    "notifications/initialized" | "ping" => Some(json_rpc_result(id, json!({}))),
    "tools/list" => Some(json_rpc_result(
      id,
      json!({
        "tools": tool_definitions()
      }),
    )),
    "tools/call" => Some(handle_tools_call(id, &params)),
    "resources/list" => Some(json_rpc_result(
      id,
      json!({
        "resources": resource_definitions()
      }),
    )),
    "resources/read" => Some(handle_resources_read(id, &params)),
    other => Some(json_rpc_error(
      id,
      -32601,
      &format!("Method not found: {other}"),
    )),
  }
}

fn handle_tools_call(id: Value, params: &Value) -> Value {
  let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
    return json_rpc_error(id, -32602, "Invalid params: missing tool 'name'");
  };
  let arguments = params
    .get("arguments")
    .cloned()
    .unwrap_or_else(|| json!({}));
  if !arguments.is_object() {
    return json_rpc_error(id, -32602, "Invalid params: 'arguments' must be an object");
  }

  match dispatch_tool(tool_name, arguments) {
    ToolOutcome::Result(res) => json_rpc_result(id, res),
    ToolOutcome::ToolError(msg) => json_rpc_result(id, error_tool_result(msg)),
    ToolOutcome::InvalidParams(msg) => json_rpc_error(id, -32602, &msg),
  }
}

fn handle_resources_read(id: Value, params: &Value) -> Value {
  let Some(uri) = params.get("uri").and_then(Value::as_str) else {
    return json_rpc_error(id, -32602, "Invalid params: missing string 'uri'");
  };

  if let Some(topic) = uri.strip_prefix("ctauri://guide/") {
    if let Some(entry) = catalog::find_guide(topic) {
      return json_rpc_result(
        id,
        json!({
          "contents": [{
            "uri": uri,
            "mimeType": "text/markdown",
            "text": entry.content
          }]
        }),
      );
    }
    return json_rpc_error(id, -32602, &format!("Unknown guide resource: {uri}"));
  }

  match uri {
    "ctauri://plugins" => json_rpc_result(
      id,
      json!({
        "contents": [{
          "uri": uri,
          "mimeType": "text/markdown",
          "text": catalog::format_plugins_markdown()
        }]
      }),
    ),
    "ctauri://permissions" => json_rpc_result(
      id,
      json!({
        "contents": [{
          "uri": uri,
          "mimeType": "text/markdown",
          "text": catalog::format_permissions_markdown()
        }]
      }),
    ),
    other => json_rpc_error(id, -32602, &format!("Unknown resource URI: {other}")),
  }
}

enum ToolOutcome {
  Result(Value),
  ToolError(String),
  InvalidParams(String),
}

fn dispatch_tool(name: &str, args: Value) -> ToolOutcome {
  match name {
    "ctauri_guide" => {
      let Some(topic) = args.get("topic").and_then(Value::as_str) else {
        return ToolOutcome::InvalidParams("missing required string field 'topic'".into());
      };
      match catalog::find_guide(topic) {
        Some(entry) => ToolOutcome::Result(text_tool_result(entry.content.to_string())),
        None => {
          let valid: Vec<&str> = catalog::GUIDE_TOPICS.iter().map(|t| t.id).collect();
          ToolOutcome::InvalidParams(format!(
            "unknown topic '{topic}'; expected one of: {}",
            valid.join(", ")
          ))
        }
      }
    }
    "ctauri_plugins" => {
      let plugin = args.get("plugin").and_then(Value::as_str);
      match catalog::query_plugins(plugin) {
        Ok(plugins) => {
          let payload = json!({ "plugins": plugins });
          ToolOutcome::Result(pretty_json_result(&payload))
        }
        Err(msg) => ToolOutcome::InvalidParams(msg),
      }
    }
    "ctauri_permissions" => {
      let plugin = args.get("plugin").and_then(Value::as_str);
      match catalog::query_permissions(plugin) {
        Ok((records, snippet)) => {
          let payload = json!({
            "permissions": records,
            "capabilities_default_json": snippet
          });
          ToolOutcome::Result(pretty_json_result(&payload))
        }
        Err(msg) => ToolOutcome::InvalidParams(msg),
      }
    }
    "ctauri_doctor" => {
      let workspace_dir = args
        .get("workspace_dir")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(Path::new);
      let report = doctor::run_doctor(workspace_dir);
      ToolOutcome::Result(pretty_json_result(&report))
    }
    "ctauri_inspect_bundle" => {
      let Some(bundle_path) = args.get("bundle_path").and_then(Value::as_str) else {
        return ToolOutcome::InvalidParams("missing required string field 'bundle_path'".into());
      };
      let report = doctor::inspect_bundle(Path::new(bundle_path));
      ToolOutcome::Result(pretty_json_result(&report))
    }
    "ctauri_list_sessions" => match cdp_proxy::list_sessions() {
      Ok(sessions) => ToolOutcome::Result(pretty_json_result(&json!({ "sessions": sessions }))),
      Err(msg) => ToolOutcome::ToolError(msg),
    },
    "ctauri_window_state" => proxy_to_bridge("cef_window_state", args),
    "ctauri_dom_snapshot" => proxy_to_bridge("cef_dom_snapshot", args),
    "ctauri_eval_js" => {
      if args.get("expression").and_then(Value::as_str).is_none() {
        return ToolOutcome::InvalidParams("missing required string field 'expression'".into());
      }
      proxy_to_bridge("cef_eval_js", args)
    }
    "ctauri_screenshot" => proxy_to_bridge("cef_screenshot", args),
    "ctauri_console_logs" => proxy_to_bridge("cef_console_logs", args),
    "ctauri_network_logs" => proxy_to_bridge("cef_network_logs", args),
    "ctauri_click" => {
      if args.get("x").and_then(Value::as_f64).is_none()
        || args.get("y").and_then(Value::as_f64).is_none()
      {
        return ToolOutcome::InvalidParams("missing required numeric fields 'x' and 'y'".into());
      }
      proxy_to_bridge("cef_click", args)
    }
    "ctauri_type_text" => {
      if args.get("text").and_then(Value::as_str).is_none() {
        return ToolOutcome::InvalidParams("missing required string field 'text'".into());
      }
      proxy_to_bridge("cef_type_text", args)
    }
    other => ToolOutcome::InvalidParams(format!("unknown tool: {other}")),
  }
}

fn proxy_to_bridge(cdp_tool_name: &str, mut args: Value) -> ToolOutcome {
  let session = args
    .as_object_mut()
    .and_then(|map| map.remove("session"))
    .and_then(|v| v.as_str().map(ToOwned::to_owned));

  match cdp_proxy::call_cdp_tool(session.as_deref(), cdp_tool_name, args) {
    Ok(result) => ToolOutcome::Result(result),
    Err(err) => ToolOutcome::ToolError(err),
  }
}

fn pretty_json_result<T: serde::Serialize>(value: &T) -> Value {
  let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string());
  text_tool_result(text)
}

fn text_tool_result(text: String) -> Value {
  json!({
    "content": [{
      "type": "text",
      "text": text
    }],
    "isError": false
  })
}

fn error_tool_result(text: String) -> Value {
  json!({
    "content": [{
      "type": "text",
      "text": text
    }],
    "isError": true
  })
}

fn json_rpc_result(id: Value, result: Value) -> Value {
  json!({
    "jsonrpc": "2.0",
    "id": id,
    "result": result
  })
}

fn json_rpc_error(id: Value, code: i32, message: &str) -> Value {
  json!({
    "jsonrpc": "2.0",
    "id": id,
    "error": {
      "code": code,
      "message": message
    }
  })
}

fn resource_definitions() -> Value {
  let mut resources: Vec<Value> = catalog::GUIDE_TOPICS
    .iter()
    .map(|topic| {
      json!({
        "uri": format!("ctauri://guide/{}", topic.id),
        "name": topic.title,
        "description": topic.summary,
        "mimeType": "text/markdown"
      })
    })
    .collect();

  resources.push(json!({
    "uri": "ctauri://plugins",
    "name": "CTauri Native Built-In Plugins",
    "description": "Metadata, Cargo features, Rust traits, JS imports, and CEF notes for all 11 built-in CTauri plugins.",
    "mimeType": "text/markdown"
  }));
  resources.push(json!({
    "uri": "ctauri://permissions",
    "name": "CTauri Native Plugin ACL Permissions",
    "description": "Exact core:<plugin>:* ACL identifiers and capabilities/default.json snippet for all 11 built-in plugins.",
    "mimeType": "text/markdown"
  }));

  Value::Array(resources)
}

fn tool_definitions() -> Value {
  let topic_ids: Vec<&str> = catalog::GUIDE_TOPICS.iter().map(|t| t.id).collect();
  let plugin_names: Vec<&str> = catalog::PLUGINS.iter().map(|p| p.name).collect();

  json!([
    {
      "name": "ctauri_guide",
      "description": "Retrieve authoritative CTauri v3 + CEF 156.6.0 guidance for a specific topic.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "topic": {
            "type": "string",
            "enum": topic_ids,
            "description": "Guide topic identifier."
          }
        },
        "required": ["topic"]
      }
    },
    {
      "name": "ctauri_plugins",
      "description": "Inspect Cargo features, Rust traits/methods, CEF notes, and @tauri-apps/api/* imports for CTauri's 11 built-in native plugins.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "plugin": {
            "type": "string",
            "enum": plugin_names,
            "description": "Optional plugin name; omit to list all 11 built-in plugins."
          }
        }
      }
    },
    {
      "name": "ctauri_permissions",
      "description": "Return exact ACL permission identifiers (core:<plugin>:default, allow-*, deny-*) and a ready-to-use capabilities/default.json snippet.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "plugin": {
            "type": "string",
            "enum": plugin_names,
            "description": "Optional plugin name; omit to include all 11 plugins."
          }
        }
      }
    },
    {
      "name": "ctauri_doctor",
      "description": "Check availability/versions of cmake, ninja, cargo-nextest, pnpm, plutil, and codesign, and locate ready-to-use CEF_PATH distributions.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "workspace_dir": {
            "type": "string",
            "description": "Optional workspace root path to also scan target/{debug,release}/build/cef-dll-sys/*/out/cef_*."
          }
        }
      }
    },
    {
      "name": "ctauri_inspect_bundle",
      "description": "Inspect a macOS .app bundle for CEF framework, all 5 Helper*.app bundles, plutil -lint status, and codesign --verify --deep --strict status.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "bundle_path": {
            "type": "string",
            "description": "Path to the built macOS .app bundle."
          }
        },
        "required": ["bundle_path"]
      }
    },
    {
      "name": "ctauri_list_sessions",
      "description": "List live CTauri mcp_bridge.rs sessions in ~/.ctauri/mcp/, automatically pruning stale PID session files.",
      "inputSchema": {
        "type": "object",
        "properties": {}
      }
    },
    {
      "name": "ctauri_window_state",
      "description": "Proxy cef_window_state to a live CTauri CEF app to query webview URL and host window title, size, position, and visibility.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>' when multiple sessions are active." }
        }
      }
    },
    {
      "name": "ctauri_dom_snapshot",
      "description": "Proxy cef_dom_snapshot to a live CTauri CEF app to capture bounded outerHTML and interactive ARIA elements.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "selector": { "type": "string", "description": "Optional CSS selector to scope the snapshot." },
          "max_html_chars": { "type": "integer", "minimum": 0, "description": "Maximum outerHTML characters returned (default: 32768)." },
          "include_interactive": { "type": "boolean", "description": "Include interactive element/ARIA summary (default: true)." }
        }
      }
    },
    {
      "name": "ctauri_eval_js",
      "description": "Proxy cef_eval_js to a live CTauri CEF app to evaluate JavaScript via CDP Runtime.evaluate.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "expression": { "type": "string", "description": "JavaScript expression to evaluate." },
          "await_promise": { "type": "boolean", "description": "Whether to await returned promises (default: true)." },
          "return_by_value": { "type": "boolean", "description": "Whether to serialize the result by value (default: true)." }
        },
        "required": ["expression"]
      }
    },
    {
      "name": "ctauri_screenshot",
      "description": "Proxy cef_screenshot to a live CTauri CEF app to capture a webview screenshot via CDP Page.captureScreenshot.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "format": { "type": "string", "enum": ["png", "jpeg", "webp"], "description": "Image encoding format (default: png)." },
          "quality": { "type": "integer", "minimum": 0, "maximum": 100, "description": "Compression quality for jpeg/webp (0-100)." },
          "from_surface": { "type": "boolean", "description": "Capture from surface (default: true)." },
          "capture_beyond_viewport": { "type": "boolean", "description": "Capture beyond viewport (default: false)." }
        }
      }
    },
    {
      "name": "ctauri_console_logs",
      "description": "Proxy cef_console_logs to read captured browser console entries from a live CTauri CEF app.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "level": { "type": "string", "description": "Optional case-insensitive level filter (e.g. log, info, warning, error)." },
          "limit": { "type": "integer", "minimum": 0, "description": "Maximum number of recent entries to return." },
          "clear": { "type": "boolean", "description": "Clear buffered entries after reading (default: false)." }
        }
      }
    },
    {
      "name": "ctauri_network_logs",
      "description": "Proxy cef_network_logs to read captured network request and response events from a live CTauri CEF app.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "url_contains": { "type": "string", "description": "Optional substring filter on URL." },
          "method": { "type": "string", "description": "Optional HTTP method filter (e.g. GET, POST)." },
          "limit": { "type": "integer", "minimum": 0, "description": "Maximum number of recent entries to return." },
          "clear": { "type": "boolean", "description": "Clear buffered entries after reading (default: false)." }
        }
      }
    },
    {
      "name": "ctauri_click",
      "description": "Proxy cef_click to dispatch a mouse click at viewport coordinates in a live CTauri CEF app.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "x": { "type": "number", "description": "Viewport X coordinate." },
          "y": { "type": "number", "description": "Viewport Y coordinate." },
          "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Mouse button (default: left)." },
          "click_count": { "type": "integer", "minimum": 1, "description": "Number of clicks (default: 1)." },
          "modifiers": { "type": "integer", "description": "Modifier key bitfield (Alt=1, Ctrl=2, Meta=4, Shift=8)." }
        },
        "required": ["x", "y"]
      }
    },
    {
      "name": "ctauri_type_text",
      "description": "Proxy cef_type_text to insert text into the focused element in a live CTauri CEF app.",
      "inputSchema": {
        "type": "object",
        "properties": {
          "session": { "type": "string", "description": "Optional PID, window_label, or '<pid>:<window_label>'." },
          "text": { "type": "string", "description": "Text to insert." }
        },
        "required": ["text"]
      }
    }
  ])
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;
  use std::io::{BufRead, BufReader, Read, Write};
  use std::net::TcpListener;
  use std::path::Path;
  use tempfile::TempDir;

  #[test]
  fn json_rpc_initialize_tools_and_resources_list() {
    let init_resp = handle_json_rpc_line(
      r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
    )
    .expect("initialize response");
    assert_eq!(init_resp["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "ctauri-mcp");

    assert!(
      handle_json_rpc_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none()
    );

    let tools_resp =
      handle_json_rpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
    let tools = tools_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 14);
    for expected in [
      "ctauri_guide",
      "ctauri_plugins",
      "ctauri_permissions",
      "ctauri_doctor",
      "ctauri_inspect_bundle",
      "ctauri_list_sessions",
      "ctauri_window_state",
      "ctauri_dom_snapshot",
      "ctauri_eval_js",
      "ctauri_screenshot",
      "ctauri_console_logs",
      "ctauri_network_logs",
      "ctauri_click",
      "ctauri_type_text",
    ] {
      assert!(
        tools.iter().any(|t| t["name"] == expected),
        "missing tool {expected}"
      );
    }

    let res_resp =
      handle_json_rpc_line(r#"{"jsonrpc":"2.0","id":3,"method":"resources/list"}"#).unwrap();
    let resources = res_resp["result"]["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 11);
    assert!(resources.iter().any(|r| r["uri"] == "ctauri://plugins"));
    assert!(resources.iter().any(|r| r["uri"] == "ctauri://permissions"));
    assert!(resources
      .iter()
      .any(|r| r["uri"] == "ctauri://guide/cef-mcp-bridge"));
  }

  #[test]
  fn catalog_guide_plugins_and_permissions_cover_all_entries() {
    for topic in [
      "cef-overview",
      "cef-setup",
      "cef-macos",
      "cef-windows",
      "cef-ipc-security",
      "cef-protocols",
      "cef-bundling",
      "cef-mcp-bridge",
      "migration-v2",
    ] {
      let call = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
          "name": "ctauri_guide",
          "arguments": { "topic": topic }
        }
      });
      let resp = handle_json_rpc_line(&call.to_string()).unwrap();
      assert_eq!(resp["result"]["isError"], false);
      let text = resp["result"]["content"][0]["text"].as_str().unwrap();
      assert!(!text.is_empty(), "empty guide text for {topic}");

      let read_res = json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "resources/read",
        "params": { "uri": format!("ctauri://guide/{topic}") }
      });
      let res = handle_json_rpc_line(&read_res.to_string()).unwrap();
      assert_eq!(res["result"]["contents"][0]["text"], text);
    }

    let plugins_resp = handle_json_rpc_line(
      r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"ctauri_plugins","arguments":{}}}"#,
    )
    .unwrap();
    let plugins_json: Value =
      serde_json::from_str(plugins_resp["result"]["content"][0]["text"].as_str().unwrap())
        .unwrap();
    assert_eq!(plugins_json["plugins"].as_array().unwrap().len(), 11);

    let keep_awake_perms = handle_json_rpc_line(
      r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"ctauri_permissions","arguments":{"plugin":"keep-awake"}}}"#,
    )
    .unwrap();
    let keep_awake_json: Value = serde_json::from_str(
      keep_awake_perms["result"]["content"][0]["text"]
        .as_str()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
      keep_awake_json["permissions"][0]["default_identifier"],
      "core:keep-awake:default"
    );

    let perms_resp = handle_json_rpc_line(
      r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ctauri_permissions","arguments":{"plugin":"clipboard-manager"}}}"#,
    )
    .unwrap();
    let perms_json: Value =
      serde_json::from_str(perms_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
      perms_json["permissions"][0]["default_identifier"],
      "core:clipboard-manager:default"
    );
    let snippet_perms = perms_json["capabilities_default_json"]["permissions"]
      .as_array()
      .unwrap();
    assert!(snippet_perms
      .iter()
      .any(|p| p == "core:clipboard-manager:allow-read-text"));
  }

  fn write_minimal_plist(path: &Path, binary_name: &str) {
    let xml = format!(
      r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>{binary_name}</string>
</dict>
</plist>
"#
    );
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, xml).unwrap();
  }

  fn build_mock_app_bundle(root: &Path, app_name: &str, include_alerts_helper: bool) -> std::path::PathBuf {
    let app_dir = root.join(format!("{app_name}.app"));
    let contents = app_dir.join("Contents");
    let macos = contents.join("MacOS");
    let frameworks = contents.join("Frameworks");

    write_minimal_plist(&contents.join("Info.plist"), app_name);
    fs::create_dir_all(&macos).unwrap();
    fs::write(macos.join(app_name), b"#!/bin/sh\n").unwrap();
    fs::create_dir_all(frameworks.join("Chromium Embedded Framework.framework")).unwrap();

    for suffix in ["", " (GPU)", " (Renderer)", " (Plugin)", " (Alerts)"] {
      if suffix == " (Alerts)" && !include_alerts_helper {
        continue;
      }
      let helper_bin = format!("{app_name} Helper{suffix}");
      let helper_contents = frameworks.join(format!("{helper_bin}.app")).join("Contents");
      write_minimal_plist(&helper_contents.join("Info.plist"), &helper_bin);
    }

    app_dir
  }

  #[test]
  fn inspect_bundle_detects_valid_and_missing_helper_bundles() {
    let tmp = TempDir::new().unwrap();
    let valid_app = build_mock_app_bundle(&tmp.path().join("valid"), "Bricks", true);
    let valid_report = doctor::inspect_bundle(&valid_app);
    assert!(
      valid_report.valid,
      "expected valid bundle, got issues: {:?}",
      valid_report.issues
    );
    assert_eq!(valid_report.helpers.len(), 5);
    assert!(valid_report.cef_framework_present);
    assert!(valid_report.main_binary_present);

    let broken_app = build_mock_app_bundle(&tmp.path().join("broken"), "Bricks", false);
    let broken_report = doctor::inspect_bundle(&broken_app);
    assert!(!broken_report.valid);
    assert!(
      broken_report
        .issues
        .iter()
        .any(|i| i.contains("Helper (Alerts).app")),
      "expected missing Alerts helper issue, got: {:?}",
      broken_report.issues
    );
  }

  #[test]
  fn cdp_proxy_http_roundtrip_and_stale_pruning() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    let server = std::thread::spawn(move || {
      let (mut stream, _) = listener.accept().unwrap();
      let mut reader = BufReader::new(&mut stream);

      let mut req_line = String::new();
      reader.read_line(&mut req_line).unwrap();
      assert!(req_line.starts_with("POST /mcp HTTP/1.1"));

      let mut auth_header = None;
      let mut host_header = None;
      let mut content_len = 0usize;
      loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
          break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
          let lower = k.trim().to_ascii_lowercase();
          if lower == "authorization" {
            auth_header = Some(v.trim().to_string());
          } else if lower == "host" {
            host_header = Some(v.trim().to_string());
          } else if lower == "content-length" {
            content_len = v.trim().parse().unwrap();
          }
        }
      }

      assert_eq!(host_header.as_deref(), Some(addr.to_string().as_str()));
      assert_eq!(auth_header.as_deref(), Some("Bearer secret-token"));

      let mut body = vec![0u8; content_len];
      reader.read_exact(&mut body).unwrap();
      let req_json: Value = serde_json::from_slice(&body).unwrap();
      assert_eq!(req_json["method"], "tools/call");
      assert_eq!(req_json["params"]["name"], "cef_eval_js");
      assert_eq!(req_json["params"]["arguments"]["expression"], "1 + 1");

      let resp_body = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": req_json["id"],
        "result": {
          "content": [{ "type": "text", "text": "{\"value\":2}" }],
          "isError": false
        }
      }))
      .unwrap();

      let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        resp_body.len()
      );
      stream.write_all(head.as_bytes()).unwrap();
      stream.write_all(&resp_body).unwrap();
      stream.flush().unwrap();
    });

    let tmp = TempDir::new().unwrap();
    let live_pid = std::process::id();
    let live_session = cdp_proxy::SessionFile {
      pid: live_pid,
      app_name: "bricks".to_string(),
      window_label: "main".to_string(),
      addr: addr.to_string(),
      token: Some("secret-token".to_string()),
      started_at_epoch_secs: 1_700_000_000,
    };
    fs::write(
      tmp.path().join("live.json"),
      serde_json::to_string(&live_session).unwrap(),
    )
    .unwrap();

    // Dead PID session should be pruned automatically on discovery.
    let stale_session = cdp_proxy::SessionFile {
      pid: 999_999_999,
      app_name: "stale-app".to_string(),
      window_label: "old".to_string(),
      addr: "127.0.0.1:1".to_string(),
      token: None,
      started_at_epoch_secs: 1_600_000_000,
    };
    let stale_path = tmp.path().join("stale.json");
    fs::write(&stale_path, serde_json::to_string(&stale_session).unwrap()).unwrap();

    let sessions = cdp_proxy::list_sessions_in_dir(tmp.path()).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].pid, live_pid);
    assert!(!stale_path.exists(), "stale session file should be pruned");

    let result = cdp_proxy::call_cdp_tool_in_dir(
      tmp.path(),
      Some("main"),
      "cef_eval_js",
      json!({ "expression": "1 + 1" }),
    )
    .unwrap();
    assert_eq!(result["isError"], false);
    assert_eq!(result["content"][0]["text"], "{\"value\":2}");

    server.join().unwrap();
  }
}
