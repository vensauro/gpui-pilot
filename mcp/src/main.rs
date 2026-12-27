//! An MCP server (stdio) that lets agents use a GPUI app like a person would:
//! build and start it, read what the window shows, click, type, drag, wait
//! and take screenshots. The app has `gpui-pilot` in it; `gpui-pilot.json`
//! says how to build and start it.

mod app;
mod config;
mod tools;

use serde_json::{Value, json};
use std::io::{BufRead, Write};

const INSTRUCTIONS: &str = "Drives a GPUI desktop app from inside, without the system's mouse or keyboard. \
app_start builds and opens it; call it again after code changes. app_snapshot says what the window shows: \
state, text fields, and elements with ids. Act by id (app_click, app_drag, app_type, app_key), then use app_wait \
instead of pausing. app_help lists what this app adds: its own commands (app_command) and places to point at. \
app_screenshot shows how it looks. The first build can take several minutes.";

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "gpui-pilot.json".into());
    if matches!(path.as_str(), "-h" | "--help") {
        println!(
            "Usage: gpui-pilot-mcp [CONFIG]\n\nAn MCP server on stdin and stdout. CONFIG is gpui-pilot.json by default."
        );
        return;
    }
    let mut app = app::App::new(path.into());
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // Notifications (no id) need no answer.
        let Some(id) = msg.get("id") else { continue };
        let result = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "gpui-pilot", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::list() })),
            "tools/call" => Ok(match tools::call(&mut app, &msg["params"]) {
                Ok(content) => json!({ "content": content }),
                Err(e) => json!({ "content": tools::text(e), "isError": true }),
            }),
            method => Err(json!({ "code": -32601, "message": format!("no method {method}") })),
        };
        let reply = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        };
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    // The agent went away: don't leave its app running.
    app.stop();
}
