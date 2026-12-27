# gpui-pilot

Lets AI agents and scripts use a running [GPUI](https://www.gpui.rs) app: read what the window shows, click, type,
drag, wait and take screenshots.

It works from inside the app, on the official `gpui` 0.3 with no patches, and with `gpui-kit` 1.1. It doesn't use the
system's mouse, keyboard or clipboard, so you can keep working meanwhile. Windows and Linux; screenshots are Windows
only so far.

Two parts:

- **`gpui-pilot`**, a library in the app. It opens a control port on 127.0.0.1.
- **`gpui-pilot-mcp`**, one MCP server for any app. It builds and starts the app and gives agents the tools.

## Setup

**1. Add the library**, behind a feature of your own that is never on by default:

```toml
[features]
pilot = ["gpui-pilot/server"]

[dependencies]
gpui-pilot = { path = "../gpui-pilot/gpui-pilot" }
```

**2. Tag what matters.** `tag(kind, id, label)` goes on any element that takes children, and does nothing without the
feature:

```rust
use gpui_pilot::Tag;

div().id("save").on_click(..).child("Save").tag("button", "save", "Save")
div().child(Input::new(&self.search)).tag("field", "search", "Search")
```

**3. Say what the app has**, once its window and main view exist:

```rust
#[cfg(feature = "pilot")]
gpui_pilot::Pilot::new(&cx.entity())
    // What snapshots show and `app_wait` can wait for.
    .state(|app, _, cx| json!({ "file": app.file, "busy": app.job.is_some() }))
    // Text fields by name: gpui-component's, or any EntityInputHandler.
    .field("search", |app, _| Some(app.search.clone()))
    // What only this app can do, such as opening files without the system's dialog.
    .command("open", "Open a file: {path}", |app, args, window, cx| {
        app.open(args["path"].as_str().ok_or("`path` is missing")?, window, cx)?;
        Ok(json!({}))
    })
    // Places that are no element. This one is used as the id "time:0:04".
    .target("time", "A time on the waveform: time:0:04", |app, at, _, _| app.point_at(at))
    .serve(window, cx);
```

Use `secret_field` for a field whose text shouldn't leave the app. gpui-component's masked inputs already give
dots instead.

**4. Say how to start it**, in `gpui-pilot.json` beside its `Cargo.toml`. `{}` is enough for a package with one
program:

```json
{
  "args": ["--data", "tests/data"]
}
```

| Key | Default | |
|---|---|---|
| `dir` | the config's folder | where commands run |
| `package`, `bin` | | for a workspace, or several programs |
| `features` | `["pilot"]` | |
| `profile` | `dev` | see [Safety](#safety) for profiles based on `release` |
| `target_dir` | `target/pilot` | apart from your usual builds |
| `args`, `env` | | always given to the app, e.g. a test data folder |
| `port` | a free one | a fixed port also lets the tools reach an app you started yourself |
| `build`, `run` | | your own commands instead of cargo's, each a list of words |

**5. Register the server.** Install it with `cargo install --path mcp`, then for Claude Code put this in the app's
`.mcp.json`:

```json
{
  "mcpServers": {
    "app": { "command": "gpui-pilot-mcp", "args": ["gpui-pilot.json"] }
  }
}
```

A first build can take minutes. If your client gives up on slow tools, build once by hand:
`cargo build --features pilot --target-dir target/pilot`.

## Tools

| | |
|---|---|
| `app_start`, `app_stop`, `app_logs` | build and open the app (or get the compiler errors), close it, read its output |
| `app_snapshot` | state, text fields, and tagged elements with their ids |
| `app_windows` | the open windows; the other tools take `window` to act on one that isn't the main one |
| `app_click`, `app_hover`, `app_scroll` | at an id, an app target, or a point; with Ctrl, Shift or Alt held |
| `app_drag` | in steps, between any two of those, with the same keys |
| `app_type`, `app_key` | text into a field; keys such as `ctrl-a backspace` |
| `app_wait` | until an element, a text or a state value is there, or gone |
| `app_help`, `app_command` | the app's own commands and targets |
| `app_action`, `app_actions` | GPUI actions by name |
| `app_screenshot` | the window, even when covered or minimized (Windows) |

## Without MCP

Start the app with `GPUI_PILOT_PORT` set. Send one JSON object per line and read one line back. `cmd` is the tool's
name without `app_`, and the rest is the tool's arguments:

```
{"cmd":"click","id":"save","modifiers":["shift"]}
{"cmd":"drag","from":"time:0:04","to":"time:0:06","steps":20}
{"cmd":"wait","state":"busy","equals":false,"timeout_ms":20000}
{"cmd":"quit"}
```

## Safety

Whoever reaches the port controls the app, so:

- It only listens on 127.0.0.1, and only when `GPUI_PILOT_PORT` is set.
- The `server` feature doesn't compile without debug assertions. For a fast build that stays on your machine, use a
  profile with `debug-assertions = true`, or turn on `gpui-pilot/allow-release`.
- There is no password: any program running on the computer can connect while the app is being driven.

The app closes when the MCP server ends, even if that was killed.

## Limits

- The app's state and commands belong to the window given to `serve`; other windows have elements and input only.
- GPUI only tells window titles on Windows (through the system) and macOS; elsewhere use the ids from `app_windows`.
- `app_stop` quits the app without closing its window first. If the app saves in `on_window_should_close`, let it do so
  in `cx.on_app_quit` too.
- Native dialogs (open, save) can't be reached. Offer a command that takes a path.
- Only tagged elements are listed. A click on one that something else covers is refused; a click at `x` and `y` goes to
  whatever is there.
- Moving the real mouse over the app's window during a drag can disturb it.
- A tag on a scrolling element itself moves with its content; put it on an element around it.
- An app takes the focus when its window opens, unless it uses `focus: !gpui_pilot::active()`.

## Developing

On Linux, GPUI needs the development files of xcb, xkbcommon, xkbcommon-x11, wayland and fontconfig to link.

```
cargo test -p gpui-pilot --features server
cargo test -p gpui-pilot-mcp
cargo test -p gpui-pilot-mcp -- --ignored
```

The last one drives both apps in `examples/` in real windows, through the MCP server.
