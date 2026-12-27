//! Drives the example apps through the MCP server, in real windows. Needs a
//! desktop, so it only runs when asked: `cargo test -p gpui-pilot-mcp -- --ignored`.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

struct Mcp {
    server: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
    id: u32,
}

impl Mcp {
    fn new(example: &str) -> Self {
        let config = format!("{}/../examples/{example}/gpui-pilot.json", env!("CARGO_MANIFEST_DIR"));
        let mut server = Command::new(env!("CARGO_BIN_EXE_gpui-pilot-mcp"))
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, from) = (server.stdin.take(), BufReader::new(server.stdout.take().unwrap()));
        let mut mcp = Self {
            server,
            to,
            from,
            id: 0,
        };
        let hello = mcp.request("initialize", json!({ "protocolVersion": "2025-06-18" }));
        assert_eq!(hello["serverInfo"]["name"], "gpui-pilot");
        assert!(mcp.request("tools/list", json!({}))["tools"].as_array().unwrap().len() > 10);
        mcp
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let msg = json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        writeln!(self.to.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        let mut reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.id);
        reply["result"].take()
    }

    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let r = self.request("tools/call", json!({ "name": tool, "arguments": args }));
        println!("{tool} {args} -> {:.300}", r["content"][0]["text"].to_string());
        match r["isError"] == true {
            true => Err(r["content"][0]["text"].as_str().unwrap().into()),
            false => Ok(r["content"].clone()),
        }
    }

    fn ok(&mut self, tool: &str, args: Value) -> String {
        let content = self.call(tool, args).unwrap();
        content[0]["text"].as_str().unwrap_or_default().to_string()
    }

    fn snapshot(&mut self) -> (Value, String) {
        let s = self.ok("app_snapshot", json!({}));
        let (state, elements) = s.split_once("\n\nelements").unwrap();
        (serde_json::from_str(state).unwrap(), elements.to_string())
    }

    fn state(&mut self) -> Value {
        self.snapshot().0["state"].take()
    }

    fn pid(started: &str) -> u32 {
        started
            .split("pid ")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
}

/// Whether the app still answers on its port.
fn answers(started: &str) -> bool {
    let port: u16 = started
        .split("port ")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

fn soon(what: &str, f: impl Fn() -> bool) {
    let since = Instant::now();
    while !f() {
        assert!(since.elapsed() < Duration::from_secs(5), "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn near(v: &Value, want: f64) {
    let v = v.as_f64().unwrap();
    assert!((v - want).abs() < 0.05, "{v} is not {want}");
}

#[test]
#[ignore = "opens a window"]
fn drives_a_gpui_kit_app() {
    let mut app = Mcp::new("kit");
    assert!(app.call("app_snapshot", json!({})).unwrap_err().contains("app_start"));
    let started = app.ok("app_start", json!({}));
    assert!(Mcp::pid(&started) > 0);

    // The config's arguments reach the app, and the snapshot has everything.
    let (snap, elements) = app.snapshot();
    assert_eq!(snap["state"]["data"], "test-data");
    assert_eq!(snap["fields"], json!({ "name": "", "password": "" }));
    assert!(elements.contains("button add \"Add\""), "{elements}");
    assert!(elements.contains("word word-1 \"quick\""), "{elements}");
    assert!(app.ok("app_logs", json!({})).contains("data folder: test-data"));

    // Click a gpui-component input and type into whatever has the focus.
    app.ok("app_click", json!({ "id": "name" }));
    app.ok("app_type", json!({ "text": "Olá, Mundo" }));
    let (snap, _) = app.snapshot();
    assert_eq!(
        (&snap["focused"], &snap["fields"]["name"]),
        (&json!("name"), &json!("Olá, Mundo"))
    );
    app.ok("app_key", json!({ "keys": "shift-left shift-left backspace" }));
    assert_eq!(app.snapshot().0["fields"]["name"], "Olá, Mun");
    app.ok("app_type", json!({ "text": "first", "replace": true }));
    app.ok("app_click", json!({ "id": "add" }));
    // By name, without a click; a masked field doesn't give its text away.
    app.ok("app_type", json!({ "field": "password", "text": "secret" }));
    assert_eq!(app.snapshot().0["fields"]["password"], "••••••");
    assert!(!app.snapshot().1.contains("secret"), "a password was shown");
    for note in ["second", "third", "fourth", "fifth", "sixth"] {
        app.ok("app_type", json!({ "field": "name", "text": note, "replace": true }));
        app.ok("app_click", json!({ "id": "add" }));
    }
    assert_eq!(app.state()["notes"][0], "first");

    // Scrolled out of view, scrolled to, and gone from view again.
    assert!(
        app.call("app_click", json!({ "id": "note-5" }))
            .unwrap_err()
            .contains("scroll")
    );
    app.ok("app_scroll", json!({ "id": "note-1", "dy": -200 }));
    app.ok("app_wait", json!({ "id": "note-5" }));
    app.ok("app_wait", json!({ "id": "note-0", "gone": true }));

    // Shift and Ctrl clicks.
    app.ok("app_click", json!({ "id": "word-1" }));
    app.ok("app_click", json!({ "id": "word-3", "modifiers": ["shift"] }));
    assert_eq!(app.state()["picked"], json!(["quick", "brown", "fox"]));
    app.ok("app_click", json!({ "id": "word-2", "modifiers": ["ctrl"] }));
    assert_eq!(app.state()["picked"], json!(["quick", "fox"]));

    // Drags between app targets, in steps; with Shift the end moves.
    app.ok(
        "app_drag",
        json!({ "from": "time:0:04", "to": "time:0:06", "steps": 7 }),
    );
    let state = app.state();
    near(&state["time"][0], 4.);
    near(&state["time"][1], 6.);
    assert_eq!(state["moves"], 7);
    app.ok(
        "app_drag",
        json!({ "from": "time:7", "to": "time:8.5", "modifiers": ["shift"] }),
    );
    let state = app.state();
    near(&state["time"][0], 4.);
    near(&state["time"][1], 8.5);
    // From a point inside an element, by so many pixels.
    app.ok(
        "app_drag",
        json!({ "from": { "id": "strip", "x": 0, "y": 5 }, "dx": 100 }),
    );
    near(&app.state()["time"][0], 0.);
    assert!(
        app.call("app_click", json!({ "id": "time:0:20" }))
            .unwrap_err()
            .contains("ends at 10")
    );

    // GPUI's own drag and drop, from one element to another.
    let before = app.state()["notes"].as_array().unwrap().len();
    app.ok("app_drag", json!({ "from": "note-5", "to": "bin" }));
    let notes = app.state()["notes"].take();
    assert_eq!(notes.as_array().unwrap().len(), before - 1);
    assert!(!notes.to_string().contains("sixth"));

    // Waiting for something slow, by text and by state, and in vain.
    app.ok("app_click", json!({ "id": "save" }));
    assert_eq!(app.state()["save"], "saving");
    app.ok("app_wait", json!({ "state": "save", "equals": "saved" }));
    app.ok("app_wait", json!({ "text": "saved" }));
    app.ok("app_wait", json!({ "text": "saving", "gone": true }));
    let late = app
        .call("app_wait", json!({ "text": "never there", "timeout_ms": 300 }))
        .unwrap_err();
    assert!(late.contains("not so after"), "{late}");

    // The app's own commands.
    let help = app.ok("app_help", json!({}));
    assert!(help.contains("select_words") && help.contains("time:0:04"), "{help}");
    app.ok(
        "app_command",
        json!({ "name": "select_words", "args": { "from": "over", "to": "lazy" } }),
    );
    assert_eq!(app.state()["picked"], json!(["over", "the", "lazy"]));
    app.ok(
        "app_command",
        json!({ "name": "open", "args": { "path": "test-data/other.txt" } }),
    );
    app.ok("app_wait", json!({ "text": "opened" }));
    assert!(
        app.call("app_command", json!({ "name": "open", "args": { "path": "none.txt" } }))
            .is_err()
    );
    assert!(
        app.call("app_command", json!({ "name": "nope" }))
            .unwrap_err()
            .contains("select_words")
    );
    assert!(app.ok("app_actions", json!({})).contains("input::"));

    // What is covered can't be clicked, as with a mouse.
    app.ok("app_click", json!({ "id": "cover" }));
    assert!(
        app.call("app_click", json!({ "id": "word-1" }))
            .unwrap_err()
            .contains("covered")
    );
    app.ok("app_click", json!({ "id": "cover" }));
    app.ok("app_click", json!({ "id": "word-1" }));

    // Another window.
    app.ok("app_click", json!({ "id": "about" }));
    let since = Instant::now();
    while !app.ok("app_windows", json!({})).contains("About") {
        assert!(since.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(100));
    }
    app.ok("app_click", json!({ "id": "thank", "window": "About" }));
    app.ok("app_wait", json!({ "text": "Thanks: 1", "window": "About" }));
    assert!(
        app.call("app_click", json!({ "id": "thank" }))
            .unwrap_err()
            .contains("no element")
    );
    assert!(
        app.call("app_click", json!({ "id": "thank", "window": "Nope" }))
            .unwrap_err()
            .contains("About")
    );

    if cfg!(windows) {
        let shot = app.call("app_screenshot", json!({})).unwrap();
        assert_eq!(shot[0]["mimeType"], "image/png");
        assert!(shot[0]["data"].as_str().unwrap().starts_with("iVBOR"));
    } else {
        assert!(
            app.call("app_screenshot", json!({}))
                .unwrap_err()
                .contains("not implemented for this platform")
        );
    }

    // A second start closes the first; stopping leaves the output readable.
    let again = app.ok("app_start", json!({ "build": false, "args": ["--data", "."] }));
    assert!(!answers(&started));
    assert_eq!(app.state()["data"], ".");
    assert_eq!(app.ok("app_stop", json!({})), "closed");
    assert!(!answers(&again));
    assert!(app.ok("app_logs", json!({})).contains("data folder: ."));

    // Killed outright, the server still takes the app with it.
    let last = app.ok("app_start", json!({ "build": false }));
    assert!(answers(&last));
    app.server.kill().unwrap();
    app.server.wait().unwrap();
    soon("the app outlived its server", || !answers(&last));
}

#[test]
#[ignore = "opens a window"]
fn drives_an_app_on_gpui_alone() {
    let mut app = Mcp::new("plain");
    let started = app.ok("app_start", json!({}));
    app.ok("app_click", json!({ "id": "more", "count": 2 }));
    app.ok("app_click", json!({ "id": "more" }));
    app.ok("app_wait", json!({ "text": "Clicked 3 times" }));
    assert!(
        app.call("app_type", json!({ "text": "x" }))
            .unwrap_err()
            .contains("focus")
    );
    app.ok("app_click", json!({ "id": "text" }));
    app.ok("app_type", json!({ "text": "Só GPUI" }));
    assert_eq!(app.snapshot().0["fields"]["text"], "Só GPUI");
    app.ok("app_type", json!({ "field": "text", "text": "new", "replace": true }));
    let (snap, _) = app.snapshot();
    assert_eq!(
        (&snap["fields"]["text"], &snap["state"]["count"]),
        (&json!("new"), &json!(3))
    );

    // The end of its input ends the server, and the app with it.
    app.to = None;
    assert!(app.server.wait().unwrap().success());
    assert!(!answers(&started));
}
