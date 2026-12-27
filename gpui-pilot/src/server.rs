//! The control port: one JSON request per line in, one JSON reply per line out.

use crate::input::{self, Target, in_window, next_frame};
use crate::tags::{self, Tagged};
use crate::{PORT_VAR, screenshot};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Context, Entity, EntityInputHandler, Focusable, Pixels, Point, Window, point, px,
};
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const COMMANDS: &str = "snapshot, windows, wait, click, drag, hover, scroll, type, key, action, actions, command, help, screenshot, hold, quit";

type State<V> = Box<dyn Fn(&mut V, &mut Window, &mut Context<V>) -> Value>;
type Command<V> = Box<dyn Fn(&mut V, &Value, &mut Window, &mut Context<V>) -> Result<Value, String>>;
type Locate<V> = Box<dyn Fn(&mut V, &str, &mut Window, &mut Context<V>) -> Result<Point<Pixels>, String>>;
type Find<V> = Box<dyn Fn(&V, &App) -> Option<Box<dyn AnyField>>>;

struct Field<V> {
    name: &'static str,
    secret: bool,
    find: Find<V>,
}

/// What an app offers to whoever drives it. `V` is its main view.
pub struct Pilot<V> {
    view: Entity<V>,
    state: State<V>,
    fields: Vec<Field<V>>,
    commands: Vec<(&'static str, &'static str, Command<V>)>,
    targets: Vec<(&'static str, &'static str, Locate<V>)>,
}

impl<V: 'static> Pilot<V> {
    pub fn new(view: &Entity<V>) -> Self {
        Self {
            view: view.clone(),
            state: Box::new(|_, _, _| json!({})),
            fields: Vec::new(),
            commands: Vec::new(),
            targets: Vec::new(),
        }
    }

    /// What the app is doing, in a few words and numbers: shown by `snapshot`,
    /// and what `wait` can wait for.
    pub fn state(mut self, f: impl Fn(&mut V, &mut Window, &mut Context<V>) -> Value + 'static) -> Self {
        self.state = Box::new(f);
        self
    }

    /// A text field, so its text is in the snapshot and `type` can go to it by
    /// name. Works with anything that takes text through GPUI, which includes
    /// gpui-component's `InputState`. Return None while it isn't on screen.
    pub fn field<I: EntityInputHandler + Focusable>(
        mut self,
        name: &'static str,
        find: impl Fn(&V, &App) -> Option<Entity<I>> + 'static,
    ) -> Self {
        self.fields.push(Field {
            name,
            secret: false,
            find: Box::new(move |v, cx| Some(Box::new(find(v, cx)?))),
        });
        self
    }

    /// A text field whose text never leaves the app, only its length.
    pub fn secret_field<I: EntityInputHandler + Focusable>(
        mut self,
        name: &'static str,
        find: impl Fn(&V, &App) -> Option<Entity<I>> + 'static,
    ) -> Self {
        self = self.field(name, find);
        self.fields.last_mut().expect("just added").secret = true;
        self
    }

    /// Something only this app can do. It gets the request's `args`, and runs
    /// on the UI thread: start long work and let `wait` watch the state.
    pub fn command(
        mut self,
        name: &'static str,
        about: &'static str,
        f: impl Fn(&mut V, &Value, &mut Window, &mut Context<V>) -> Result<Value, String> + 'static,
    ) -> Self {
        self.commands.push((name, about, Box::new(f)));
        self
    }

    /// Places the app can point at that are no element, such as a time on a
    /// waveform. Used as "prefix:rest" wherever an element id goes; `f` gets
    /// the rest and returns a point in the window.
    pub fn target(
        mut self,
        prefix: &'static str,
        about: &'static str,
        f: impl Fn(&mut V, &str, &mut Window, &mut Context<V>) -> Result<Point<Pixels>, String> + 'static,
    ) -> Self {
        self.targets.push((prefix, about, Box::new(f)));
        self
    }

    /// Opens the control port on 127.0.0.1, if `GPUI_PILOT_PORT` asks for it.
    pub fn serve(self, window: &Window, cx: &mut App) {
        let Ok(port) = std::env::var(PORT_VAR) else { return };
        let listener = match port
            .parse()
            .map_err(|_| "not a port".to_string())
            .and_then(|port: u16| TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string()))
        {
            Ok(l) => l,
            Err(e) => return eprintln!("gpui-pilot: cannot listen on 127.0.0.1:{port}: {e}"),
        };
        eprintln!("gpui-pilot: listening on 127.0.0.1:{port}");
        let (tx, rx) = async_channel::unbounded::<Request>();
        if std::env::var_os(HOLD_VAR).is_some() {
            // It may have been killed while the app was still starting.
            let tx = tx.clone();
            std::thread::spawn(move || {
                std::thread::sleep(HOLD_WAIT);
                if !HELD.load(Relaxed) {
                    quit(&tx);
                }
            });
        }
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let tx = tx.clone();
                std::thread::spawn(move || connection(conn, tx));
            }
        });
        let win = window.window_handle();
        // Holds no strong reference, so the app can still drop its view.
        let view = self.view.downgrade();
        let Pilot {
            state,
            fields,
            commands,
            targets,
            ..
        } = self;
        cx.spawn(async move |cx| {
            while let Ok((req, reply)) = rx.recv().await {
                let r = match view.upgrade() {
                    Some(view) => {
                        let mut session = Session {
                            view,
                            state: &state,
                            fields: &fields,
                            commands: &commands,
                            targets: &targets,
                            main: win,
                            win,
                            cx,
                        };
                        match session.choose(&req["window"]) {
                            Ok(()) => session.handle(&req).await,
                            Err(e) => Err(e),
                        }
                    }
                    None => Err("the app's main view is gone".into()),
                };
                _ = reply.send(r.unwrap_or_else(|e| json!({ "error": e }))).await;
            }
        })
        .detach();
    }
}

/// Set by whoever starts the app and means to `hold` it.
const HOLD_VAR: &str = "GPUI_PILOT_HOLD";
/// How long the app waits for that.
const HOLD_WAIT: Duration = Duration::from_secs(60);
static HELD: AtomicBool = AtomicBool::new(false);

fn quit(tx: &async_channel::Sender<Request>) {
    _ = tx.send_blocking((json!({ "cmd": "quit" }), async_channel::bounded(1).0));
}

type Request = (Value, async_channel::Sender<Value>);

fn connection(conn: TcpStream, tx: async_channel::Sender<Request>) {
    let Ok(read) = conn.try_clone() else { return };
    let mut out = conn;
    let mut hold = false;
    for line in BufReader::new(read).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            // Hang up: a web page could otherwise reach the port with a
            // request whose headers are ignored and whose body is a command.
            _ = writeln!(out, "{}", json!({ "error": "not JSON" }));
            break;
        };
        let reply = if req["cmd"] == "hold" {
            hold = true;
            HELD.store(true, Relaxed);
            json!({ "ok": true })
        } else {
            let (rtx, rrx) = async_channel::bounded(1);
            if tx.send_blocking((req, rtx)).is_err() {
                break;
            }
            rrx.recv_blocking()
                .unwrap_or_else(|_| json!({ "error": "the app is closing" }))
        };
        if writeln!(out, "{reply}").is_err() {
            break;
        }
    }
    // Whoever started the app is gone, however it ended.
    if hold {
        quit(&tx);
    }
}

/// A text field of any type.
trait AnyField {
    fn is_focused(&self, window: &Window, cx: &App) -> bool;
    fn focus(&self, window: &mut Window, cx: &mut App);
    fn text(&self, window: &mut Window, cx: &mut App) -> String;
    fn clear(&self, window: &mut Window, cx: &mut App);
}

/// For fields that don't tell their length; they clamp ranges to their text.
const WHOLE: usize = i32::MAX as usize;

impl<I: EntityInputHandler + Focusable> AnyField for Entity<I> {
    fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle(cx), cx);
    }

    fn text(&self, window: &mut Window, cx: &mut App) -> String {
        self.update(cx, |i, cx| {
            let len = i.text_length_utf16(window, cx).unwrap_or(WHOLE);
            i.text_for_range(0..len, &mut None, window, cx).unwrap_or_default()
        })
    }

    fn clear(&self, window: &mut Window, cx: &mut App) {
        self.update(cx, |i, cx| {
            let len = i.text_length_utf16(window, cx).unwrap_or(WHOLE);
            i.replace_text_in_range(Some(0..len), "", window, cx);
        })
    }
}

struct Session<'a, V> {
    view: Entity<V>,
    state: &'a State<V>,
    fields: &'a [Field<V>],
    commands: &'a [(&'static str, &'static str, Command<V>)],
    targets: &'a [(&'static str, &'static str, Locate<V>)],
    /// The one given to `serve`, and the one this request is about.
    main: AnyWindowHandle,
    win: AnyWindowHandle,
    cx: &'a mut AsyncApp,
}

impl<V: 'static> Session<'_, V> {
    /// Every open window: its handle, title and size.
    fn windows(&mut self) -> Vec<(AnyWindowHandle, String, [f32; 2])> {
        let all = self.cx.update(|cx| cx.windows());
        let seen = all.into_iter().filter_map(|win| {
            in_window(win, self.cx, |window, _| {
                let size = window.viewport_size();
                (win, screenshot::title(window), [size.width.into(), size.height.into()])
            })
            .ok()
        });
        seen.collect()
    }

    /// Turns to the window a request names by id or title, if it does.
    fn choose(&mut self, name: &Value) -> Result<(), String> {
        if name.is_null() {
            return Ok(());
        }
        let windows = self.windows();
        let mut same = windows.iter().filter(|(win, title, _)| match name.as_u64() {
            Some(id) => win.window_id().as_u64() == id,
            None => name == title.as_str(),
        });
        match (same.next(), same.next()) {
            (Some((win, _, _)), None) => self.win = *win,
            (Some(_), Some(_)) => return Err(format!("several windows are called {name}; use an id from windows")),
            _ => {
                let titles: Vec<_> = windows.iter().map(|w| format!("{:?}", w.1)).collect();
                return Err(format!("no window {name}; there are: {}", titles.join(", ")));
            }
        }
        Ok(())
    }

    async fn handle(&mut self, req: &Value) -> Result<Value, String> {
        let win = self.win;
        let modifiers = input::modifiers(&req["modifiers"])?;
        let ok = json!({ "ok": true });
        match req["cmd"].as_str().unwrap_or_default() {
            "snapshot" => {
                let (tags, mut snap) = self.look()?;
                snap["elements"] = tags::to_json(&tags, req["all"].as_bool().unwrap_or(false));
                Ok(snap)
            }
            "windows" => {
                let main = self.main;
                let about = |(win, title, size): (AnyWindowHandle, String, [f32; 2])| json!({ "id": win.window_id().as_u64(), "title": title, "size": size, "main": win == main });
                Ok(json!({ "windows": self.windows().into_iter().map(about).collect::<Vec<_>>() }))
            }
            "wait" => self.wait(req).await,
            "click" => {
                let at = self.locate(req, true)?;
                let count = req["count"].as_u64().unwrap_or(1).clamp(1, 5) as usize;
                input::click(at, input::button(&req["button"])?, count, modifiers, win, self.cx).await?;
                Ok(json!({ "ok": true, "at": xy(at) }))
            }
            "drag" => {
                let from = self.locate(&req["from"], true).map_err(|e| format!("`from`: {e}"))?;
                let to = if req["to"].is_null() {
                    let by = (tags::number(&req["dx"]), tags::number(&req["dy"]));
                    if by == (None, None) {
                        return Err("say where to drag: `to`, or `dx` and `dy`".into());
                    }
                    from + point(by.0.unwrap_or_default(), by.1.unwrap_or_default())
                } else {
                    self.locate(&req["to"], false).map_err(|e| format!("`to`: {e}"))?
                };
                let steps = req["steps"].as_u64().unwrap_or(10).clamp(1, 500);
                let pause = Duration::from_millis(req["duration_ms"].as_u64().unwrap_or(0).min(60_000) / steps);
                let button = input::button(&req["button"])?;
                input::drag((from, to), steps as usize, pause, button, modifiers, win, self.cx).await?;
                Ok(json!({ "ok": true, "from": xy(from), "to": xy(to) }))
            }
            "hover" => {
                let at = self.locate(req, false)?;
                input::hover(at, modifiers, win, self.cx).await?;
                // Long enough for a tooltip.
                let wait = req["wait_ms"].as_u64().unwrap_or(700).min(60_000);
                self.cx.background_executor().timer(Duration::from_millis(wait)).await;
                next_frame(win, self.cx).await?;
                Ok(json!({ "ok": true, "at": xy(at) }))
            }
            "scroll" => {
                let at = self.locate(req, false)?;
                let (dx, dy) = (tags::number(&req["dx"]), tags::number(&req["dy"]));
                let down = if dx.is_none() { px(-200.) } else { px(0.) };
                input::scroll(
                    at,
                    point(dx.unwrap_or_default(), dy.unwrap_or(down)),
                    modifiers,
                    win,
                    self.cx,
                )
                .await?;
                Ok(ok)
            }
            "type" => {
                let text = req["text"].as_str().ok_or("`text` is missing")?;
                self.type_text(text, req["field"].as_str(), req["replace"].as_bool().unwrap_or(false))
                    .await
            }
            "key" => {
                let keys = req["keys"]
                    .as_str()
                    .ok_or("`keys` is missing, e.g. \"enter\" or \"ctrl-a backspace\"")?;
                input::keys(keys, win, self.cx).await?;
                Ok(ok)
            }
            "action" => {
                let name = req["name"].as_str().ok_or("`name` is missing; `actions` lists them")?;
                let data = req.get("data").filter(|d| !d.is_null()).cloned();
                let action = self
                    .cx
                    .update(|cx| cx.build_action(name, data))
                    .map_err(|e| e.to_string())?;
                in_window(win, self.cx, |window, cx| window.dispatch_action(action, cx))?;
                next_frame(win, self.cx).await?;
                Ok(ok)
            }
            "actions" => Ok(json!({ "actions": self.cx.update(|cx| cx.all_action_names().to_vec()) })),
            "command" => {
                let name = req["name"]
                    .as_str()
                    .ok_or("`name` is missing; `help` lists the app's commands")?;
                let (_, _, f) = self.commands.iter().find(|(n, _, _)| *n == name).ok_or_else(|| {
                    let names: Vec<_> = self.commands.iter().map(|c| c.0).collect();
                    format!("the app has no command {name:?}; it has: {}", names.join(", "))
                })?;
                let no_args = json!({});
                let args = req.get("args").filter(|a| !a.is_null()).unwrap_or(&no_args);
                let view = self.view.clone();
                let result = in_window(win, self.cx, |window, cx| {
                    view.update(cx, |v, cx| f(v, args, window, cx))
                })??;
                next_frame(win, self.cx).await?;
                Ok(json!({ "ok": true, "result": result }))
            }
            "help" => {
                let named = |list: Vec<(&str, &str)>| -> Map<String, Value> {
                    list.into_iter()
                        .map(|(name, about)| (name.into(), json!(about)))
                        .collect()
                };
                Ok(json!({
                    "commands": named(self.commands.iter().map(|c| (c.0, c.1)).collect()),
                    "targets": named(self.targets.iter().map(|t| (t.0, t.1)).collect()),
                    "fields": self.fields.iter().map(|f| f.name).collect::<Vec<_>>(),
                }))
            }
            "screenshot" => {
                next_frame(win, self.cx).await?;
                let path = match req["path"].as_str() {
                    Some(p) => p.into(),
                    None => {
                        let ms = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_millis());
                        std::env::temp_dir().join("gpui-pilot").join(format!("shot-{ms}.png"))
                    }
                };
                let (w, h) = in_window(win, self.cx, |window, _| screenshot::save(window, &path))??;
                Ok(json!({ "path": path, "width": w, "height": h }))
            }
            "quit" => {
                self.cx
                    .spawn(async |cx| {
                        // The reply goes out first.
                        cx.background_executor().timer(Duration::from_millis(50)).await;
                        cx.update(|cx| cx.quit());
                    })
                    .detach();
                Ok(ok)
            }
            cmd => Err(format!("unknown cmd {cmd:?}; the commands are {COMMANDS}")),
        }
    }

    /// Everything a snapshot says, apart from the elements, which come first.
    fn look(&mut self) -> Result<(Vec<Tagged>, Value), String> {
        let view = self.view.clone();
        // The app's state is its main view's, whichever window is looked at.
        let state = in_window(self.main, self.cx, |window, cx| {
            view.update(cx, |v, cx| (self.state)(v, window, cx))
        })?;
        in_window(self.win, self.cx, |window, cx| {
            let tags = tags::collect(window, cx);
            let mut focused = None;
            let mut fields = Map::new();
            for f in self.fields {
                let Some(field) = (f.find)(view.read(cx), cx) else {
                    continue;
                };
                if field.is_focused(window, cx) {
                    focused = Some(f.name);
                }
                let text = field.text(window, cx);
                let shown = if f.secret {
                    format!("({} characters, hidden)", text.chars().count())
                } else {
                    text
                };
                fields.insert(f.name.into(), json!(shown));
            }
            let size = window.viewport_size();
            let snap = json!({
                "window": {
                    "width": f32::from(size.width),
                    "height": f32::from(size.height),
                    "scale": window.scale_factor(),
                    "active": window.is_window_active(),
                },
                "state": state,
                "fields": fields,
                "focused": focused,
            });
            (tags, snap)
        })
    }

    /// The point a request means: an element, an app target or plain numbers.
    /// To `press` an element, it has to be one a mouse could reach.
    fn locate(&mut self, at: &Value, press: bool) -> Result<Point<Pixels>, String> {
        let (id, offset) = match Target::read(at)? {
            Target::Window(at) => return Ok(at),
            Target::Named(id, offset) => (id, offset),
        };
        let view = self.view.clone();
        in_window(self.win, self.cx, |window, cx| {
            let tags = tags::collect(window, cx);
            if let Some((tag, at)) = tags::locate(&tags, id, offset)? {
                if press && let Some(why) = tag.blocked(at, window) {
                    return Err(format!("{id:?} {why}"));
                }
                return Ok(at);
            }
            if let Some((prefix, rest)) = id.split_once(':')
                && let Some((_, _, f)) = self.targets.iter().find(|t| t.0 == prefix)
            {
                let at = view.update(cx, |v, cx| f(v, rest, window, cx))?;
                return Ok(at + point(offset.0.unwrap_or_default(), offset.1.unwrap_or_default()));
            }
            let ids: Vec<&str> = tags
                .iter()
                .filter(|t| t.visible() && !t.id.is_empty())
                .map(|t| &*t.id)
                .collect();
            Err(format!("no element {id:?} on screen; there are: {}", ids.join(", ")))
        })?
    }

    async fn type_text(&mut self, text: &str, field: Option<&str>, replace: bool) -> Result<Value, String> {
        let view = self.view.clone();
        let find = |window: &Window, cx: &App| -> Result<_, String> {
            let v = view.read(cx);
            let Some(name) = field else {
                let mut there = self.fields.iter().filter_map(|f| Some((f.name, (f.find)(v, cx)?)));
                return Ok(there.find(|(_, f)| f.is_focused(window, cx)));
            };
            let f = self.fields.iter().find(|f| f.name == name).ok_or_else(|| {
                let names: Vec<_> = self.fields.iter().map(|f| f.name).collect();
                format!("no field {name:?}; the fields are: {}", names.join(", "))
            })?;
            Ok(Some((
                f.name,
                (f.find)(v, cx).ok_or_else(|| format!("the field {name:?} is not on screen now"))?,
            )))
        };
        let (name, known) = in_window(self.win, self.cx, |window, cx| {
            let Some((name, f)) = find(window, cx)? else {
                return Ok::<_, String>((None, false));
            };
            if field.is_some() {
                f.focus(window, cx);
            }
            if replace {
                f.clear(window, cx);
            }
            Ok((Some(name), true))
        })??;
        if replace && !known {
            // A field the app didn't name: select its text as a person would.
            let all = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };
            input::keys(&format!("{all} backspace"), self.win, self.cx).await?;
        }
        // A field that just got the focus takes text only once it is drawn so.
        next_frame(self.win, self.cx).await?;
        input::text(text, self.win, self.cx).await?;
        Ok(json!({ "ok": true, "field": name }))
    }

    async fn wait(&mut self, req: &Value) -> Result<Value, String> {
        let timeout = Duration::from_millis(req["timeout_ms"].as_u64().unwrap_or(5000).min(600_000));
        let since = Instant::now();
        loop {
            let (tags, snap) = self.look()?;
            let (met, now) = met(req, &tags, &snap)?;
            let ms = since.elapsed().as_millis() as u64;
            if met {
                return Ok(json!({ "ok": true, "after_ms": ms, "now": now }));
            }
            if since.elapsed() >= timeout {
                return Err(format!("not so after {ms} ms; now: {now}"));
            }
            self.cx.background_executor().timer(Duration::from_millis(50)).await;
        }
    }
}

fn xy(p: Point<Pixels>) -> [f32; 2] {
    [p.x.into(), p.y.into()]
}

/// Whether what `wait` waits for is so, and what is there now.
fn met(req: &Value, tags: &[Tagged], snap: &Value) -> Result<(bool, Value), String> {
    let gone = req["gone"].as_bool().unwrap_or(false);
    let (there, now) = if let Some(id) = req["id"].as_str() {
        let tag = tags.iter().find(|t| t.id == id && t.visible());
        (
            tag.is_some(),
            tag.map_or(json!("no such element on screen"), |t| json!(t.label.as_ref())),
        )
    } else if let Some(text) = req["text"].as_str() {
        let labels = tags.iter().filter(|t| t.visible()).map(|t| t.label.as_ref());
        let fields = snap["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, v)| v.as_str());
        let found = labels.chain(fields).find(|s| s.contains(text));
        (
            found.is_some(),
            found.map_or(json!("no such text on screen"), |s| json!(s)),
        )
    } else if let Some(path) = req["state"].as_str() {
        let pointer = if path.starts_with('/') {
            path.into()
        } else {
            format!("/{}", path.replace('.', "/"))
        };
        let now = snap["state"].pointer(&pointer).cloned().unwrap_or_default();
        let there = match req.get("equals") {
            Some(want) => same(&now, want),
            None => !matches!(now, Value::Null | Value::Bool(false)),
        };
        (there, now)
    } else {
        return Err("say what to wait for: `id`, `text` or `state`".into());
    };
    Ok((there != gone, now))
}

/// Equal, with 1 and 1.0 being the same number.
fn same(a: &Value, b: &Value) -> bool {
    a == b || matches!((a.as_f64(), b.as_f64()), (Some(a), Some(b)) if (a - b).abs() < 1e-6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, size};

    fn wait_for(req: Value) -> bool {
        let area = |w| Bounds::new(point(px(0.), px(0.)), size(px(w), px(9.)));
        let tag = |id: &'static str, label: &'static str, w| Tagged {
            kind: "text",
            hitbox: None,
            id: id.into(),
            label: label.into(),
            bounds: area(9.),
            shown: area(w),
        };
        let tags = [tag("status", "Saved to disk", 9.), tag("below", "Far down", 0.)];
        let snap =
            json!({ "state": { "busy": false, "count": 2, "file": { "name": "a.wav" } }, "fields": { "q": "olá" } });
        met(&req, &tags, &snap).unwrap().0
    }

    #[test]
    fn waits_for_elements_and_text() {
        assert!(wait_for(json!({ "id": "status" })));
        assert!(!wait_for(json!({ "id": "below" })));
        assert!(wait_for(json!({ "id": "below", "gone": true })));
        assert!(wait_for(json!({ "text": "Saved" })));
        assert!(wait_for(json!({ "text": "olá" })));
        assert!(wait_for(json!({ "text": "Far", "gone": true })));
    }

    #[test]
    fn waits_for_state() {
        assert!(wait_for(json!({ "state": "count", "equals": 2.0 })));
        assert!(wait_for(json!({ "state": "file.name", "equals": "a.wav" })));
        assert!(wait_for(json!({ "state": "/file/name" })));
        assert!(!wait_for(json!({ "state": "busy" })));
        assert!(wait_for(json!({ "state": "busy", "equals": false })));
        assert!(wait_for(json!({ "state": "count", "equals": 3, "gone": true })));
        assert!(!wait_for(json!({ "state": "nothing.here" })));
        assert!(met(&json!({}), &[], &json!({})).is_err());
    }

    /// Talks to `connection` over a real socket, with a stand-in for the app.
    fn talk(lines: &str) -> (Vec<Value>, Vec<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (tx, rx) = async_channel::unbounded::<Request>();
        let conn = listener.accept().unwrap().0;
        let server = std::thread::spawn(move || connection(conn, tx));
        client.write_all(lines.as_bytes()).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut asked = Vec::new();
        while let Ok((req, reply)) = rx.recv_blocking() {
            _ = reply.send_blocking(json!({ "did": req["cmd"] }));
            asked.push(req);
        }
        server.join().unwrap();
        (
            asked,
            BufReader::new(client)
                .lines()
                .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
                .collect(),
        )
    }

    #[test]
    fn answers_line_by_line() {
        let (asked, replies) = talk("{\"cmd\":\"a\"}\n\n{\"cmd\":\"b\"}\n");
        assert_eq!(asked.len(), 2);
        assert_eq!(replies, [json!({ "did": "a" }), json!({ "did": "b" })]);
    }

    #[test]
    fn hangs_up_on_web_pages() {
        let (asked, replies) = talk("POST / HTTP/1.1\nHost: x\n\n{\"cmd\":\"quit\"}\n");
        assert!(asked.is_empty());
        assert_eq!(replies.len(), 1);
    }

    #[test]
    fn quits_when_the_holder_goes() {
        let (asked, replies) = talk("{\"cmd\":\"hold\"}\n");
        assert_eq!(asked, [json!({ "cmd": "quit" })]);
        assert_eq!(replies, [json!({ "ok": true })]);
    }
}
