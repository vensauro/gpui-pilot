//! The tools agents see, and how each is carried out.

use crate::app::App;
use base64::Engine;
use serde_json::{Map, Value, json};

/// An object schema's properties with others added.
fn with(base: &Value, more: Value) -> Value {
    let mut all: Map<String, Value> = base.as_object().cloned().unwrap_or_default();
    all.extend(more.as_object().cloned().unwrap_or_default());
    Value::Object(all)
}

pub fn list() -> Value {
    let modifiers = json!({ "modifiers": {
        "type": "array", "items": { "type": "string", "enum": ["ctrl", "shift", "alt", "cmd"] },
        "description": "Keys held meanwhile (cmd is the Windows or Super key elsewhere)"
    } });
    let button = json!({ "button": { "type": "string", "enum": ["left", "right", "middle"] } });
    let target = json!({
        "id": { "type": "string", "description": "An element id from app_snapshot, or an app target such as \"wave:0:04\" (see app_help)" },
        "x": { "type": "number", "description": "Pixels: from the element's left with id, else from the window's" },
        "y": { "type": "number", "description": "Pixels: from the element's top with id, else from the window's" },
    });
    let end = |what: &str| {
        json!({
            "description": format!("{what}: an id or app target, or {{id, x, y}} as in app_click"),
            "anyOf": [{ "type": "string" }, { "type": "object", "properties": target }],
        })
    };
    let pointer = with(&target, modifiers.clone());
    let tool = |name: &str, about: &str, required: &[&str], mut properties: Value| {
        // Whatever looks at a window or acts on it can say which one.
        let whole_app = ["start", "stop", "logs", "windows", "help", "command", "actions"];
        if !whole_app.contains(&name.trim_start_matches("app_")) {
            properties["window"] = json!({
                "type": ["integer", "string"],
                "description": "An id or title from app_windows (default: the main window)",
            });
        }
        json!({
            "name": name,
            "description": about,
            "inputSchema": { "type": "object", "required": required, "properties": properties },
        })
    };
    json!([
        tool(
            "app_start",
            "Build the app and open it, closing the one opened before. Use it again after changing code. \
             Gives the compiler errors if the build fails.",
            &[],
            json!({
                "args": { "type": "array", "items": { "type": "string" }, "description": "Added to the arguments in gpui-pilot.json" },
                "build": { "type": "boolean", "description": "Build first (default true)" },
            }),
        ),
        tool("app_stop", "Close the app.", &[], json!({})),
        tool(
            "app_snapshot",
            "What the window shows now: the app's state, its text fields, and the elements on screen \
             (kind, id, label, position). Use the ids in other tools.",
            &[],
            json!({ "all": { "type": "boolean", "description": "Also list elements scrolled out of view" } }),
        ),
        tool(
            "app_windows",
            "List the app's open windows. Other tools act on the main one unless given `window`.",
            &[],
            json!({}),
        ),
        tool(
            "app_wait",
            "Wait until something is so, and fail if it isn't in time. Give one of id (an element is on screen), \
             text (some label or field contains it) or state (a value in the snapshot's state).",
            &[],
            json!({
                "id": { "type": "string" },
                "text": { "type": "string" },
                "state": { "type": "string", "description": "A path such as \"job.done\"; without equals, waits until it is neither null nor false" },
                "equals": { "description": "The value `state` should have" },
                "gone": { "type": "boolean", "description": "Wait for the opposite: gone from the screen, or not equal" },
                "timeout_ms": { "type": "integer", "description": "Default 5000" },
            }),
        ),
        tool(
            "app_click",
            "Click an element, an app target or a point in the window.",
            &[],
            with(
                &with(&pointer, button.clone()),
                json!({ "count": { "type": "integer", "description": "2 for a double click" } })
            ),
        ),
        tool(
            "app_drag",
            "Press at one place, move in steps and let go at another, given by `to` or by `dx` and `dy`.",
            &["from"],
            with(
                &with(&modifiers, button),
                json!({
                    "from": end("Where to press"),
                    "to": end("Where to let go"),
                    "dx": { "type": "number", "description": "Pixels right, instead of `to`" },
                    "dy": { "type": "number", "description": "Pixels down, instead of `to`" },
                    "steps": { "type": "integer", "description": "Moves on the way, a frame drawn after each (default 10)" },
                    "duration_ms": { "type": "integer", "description": "Spread the moves over this long" },
                })
            ),
        ),
        tool(
            "app_hover",
            "Move the mouse somewhere without clicking and wait a moment, to see hover styles and tooltips.",
            &[],
            with(
                &pointer,
                json!({ "wait_ms": { "type": "integer", "description": "Default 700" } })
            ),
        ),
        tool(
            "app_scroll",
            "Scroll at an element, an app target or a point.",
            &[],
            with(
                &pointer,
                json!({
                    "dy": { "type": "number", "description": "Pixels; negative goes down (default -200)" },
                    "dx": { "type": "number", "description": "Pixels; negative goes right" },
                })
            ),
        ),
        tool(
            "app_type",
            "Type text into the focused text field, or into `field` (names are in the snapshot).",
            &["text"],
            json!({
                "text": { "type": "string" },
                "field": { "type": "string" },
                "replace": { "type": "boolean", "description": "Replace what the field holds (default: insert)" },
            }),
        ),
        tool(
            "app_key",
            "Press keys, separated by spaces: \"enter\", \"ctrl-a backspace\", \"shift-right\". Use app_type for text.",
            &["keys"],
            json!({ "keys": { "type": "string" } }),
        ),
        tool(
            "app_help",
            "What this app adds: its own commands (for app_command), its targets (usable as an id), and its field names.",
            &[],
            json!({}),
        ),
        tool(
            "app_command",
            "Run one of the app's own commands, such as opening a file by path. app_help lists them.",
            &["name"],
            json!({ "name": { "type": "string" }, "args": { "type": "object" } }),
        ),
        tool(
            "app_action",
            "Dispatch a GPUI action by name to the focused element. app_actions lists them.",
            &["name"],
            json!({ "name": { "type": "string" }, "data": { "description": "The action's fields, if it has any" } }),
        ),
        tool("app_actions", "List the GPUI actions the app knows.", &[], json!({})),
        tool(
            "app_screenshot",
            "A picture of the window, even when others cover it. Windows only; not while minimized.",
            &[],
            json!({ "path": { "type": "string", "description": "Where to save the PNG (default: a temporary file)" } }),
        ),
        tool(
            "app_logs",
            "The end of what the app has printed since it started, also after it has ended.",
            &[],
            json!({ "lines": { "type": "integer", "description": "Default 60" } }),
        ),
    ])
}

pub fn text(s: impl Into<String>) -> Vec<Value> {
    vec![json!({ "type": "text", "text": s.into() })]
}

pub fn call(app: &mut App, params: &Value) -> Result<Vec<Value>, String> {
    let name = params["name"].as_str().unwrap_or_default();
    let mut args = params["arguments"].clone();
    if !args.is_object() {
        args = json!({});
    }
    match name {
        "app_start" => app.start(&args).map(text),
        "app_stop" => Ok(text(if app.stop() { "closed" } else { "it was not running" })),
        "app_logs" => Ok(text(app.logs(args["lines"].as_u64().unwrap_or(60) as usize))),
        "app_snapshot" | "app_windows" | "app_wait" | "app_click" | "app_drag" | "app_hover" | "app_scroll"
        | "app_type" | "app_key" | "app_help" | "app_command" | "app_action" | "app_actions" | "app_screenshot" => {
            args["cmd"] = json!(name.trim_start_matches("app_"));
            let v = app.send(&args)?;
            match name {
                "app_snapshot" => Ok(text(snapshot(v))),
                "app_screenshot" => picture(&v),
                "app_help" => Ok(text(serde_json::to_string_pretty(&v).unwrap_or_default())),
                _ => Ok(text(v.to_string())),
            }
        }
        _ => Err(format!("no tool {name}")),
    }
}

/// The state as indented JSON, then a line per element.
fn snapshot(mut v: Value) -> String {
    let elements = v.as_object_mut().and_then(|o| o.remove("elements")).unwrap_or_default();
    let mut s = serde_json::to_string_pretty(&v).unwrap_or_default();
    s.push_str("\n\nelements (kind id \"label\" @x,y wxh):");
    for e in elements.as_array().into_iter().flatten() {
        let word = |k: &str| e[k].as_str().unwrap_or("-").to_string();
        let hidden = if e["hidden"] == true {
            " (scrolled out of view)"
        } else {
            ""
        };
        s.push_str(&format!(
            "\n{} {} {} @{},{} {}x{}{hidden}",
            word("kind"),
            word("id"),
            e["label"],
            e["x"],
            e["y"],
            e["w"],
            e["h"],
        ));
    }
    s
}

fn picture(v: &Value) -> Result<Vec<Value>, String> {
    let path = v["path"].as_str().ok_or("no path in the answer")?;
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let about = format!("{}x{} px, saved at {path}", v["width"], v["height"]);
    Ok(vec![
        json!({ "type": "image", "data": data, "mimeType": "image/png" }),
        json!({ "type": "text", "text": about }),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_well_formed() {
        let list = list();
        for t in list.as_array().unwrap() {
            let schema = &t["inputSchema"];
            for name in schema["required"].as_array().unwrap() {
                assert!(schema["properties"][name.as_str().unwrap()].is_object(), "{t}");
            }
            // Every tool listed is known: with no app, none says "no tool".
            let name = t["name"].as_str().unwrap();
            let mut app = App::new("no/such.json".into());
            if let Err(e) = call(&mut app, &json!({ "name": name })) {
                assert!(!e.contains("no tool"), "{e}");
            }
        }
    }

    #[test]
    fn writes_snapshots_as_lines() {
        let s = snapshot(json!({ "state": { "n": 1 }, "elements": [
            { "kind": "button", "id": "ok", "label": "OK", "x": 1.0, "y": 2.0, "w": 3.0, "h": 4.0 },
            { "kind": "text", "label": "far", "x": 0, "y": 0, "w": 1, "h": 1, "hidden": true },
        ] }));
        assert!(s.contains("\"n\": 1"));
        assert!(s.contains("button ok \"OK\" @1.0,2.0 3.0x4.0"), "{s}");
        assert!(s.ends_with("text - \"far\" @0,0 1x1 (scrolled out of view)"), "{s}");
    }
}
