//! Words to select and a strip of time to drag on, as in an audio editor.

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use gpui_pilot::Tag;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// How much time the strip shows.
const SECONDS: f32 = 10.;

struct Demo {
    data: PathBuf,
    name: Entity<InputState>,
    password: Entity<InputState>,
    notes: Vec<String>,
    words: Vec<String>,
    picked: Vec<usize>,
    /// Where the strip was last drawn.
    strip: Rc<Cell<Bounds<Pixels>>>,
    /// The selected time, in seconds, and whether it is being dragged.
    time: Option<(f32, f32)>,
    dragging: bool,
    moves: usize,
    save: &'static str,
    /// A panel over the lower part of the window.
    panel: bool,
}

impl Demo {
    fn new(data: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self {
            name: cx.new(|cx| InputState::new(window, cx).placeholder("A note")),
            password: cx.new(|cx| InputState::new(window, cx).placeholder("Password").masked(true)),
            notes: Vec::new(),
            words: Vec::new(),
            picked: Vec::new(),
            strip: Default::default(),
            time: None,
            dragging: false,
            moves: 0,
            save: "not saved",
            panel: false,
            data,
        };
        #[cfg(feature = "pilot")]
        pilot(window, cx);
        this
    }

    fn open(&mut self, path: PathBuf) -> Result<(), String> {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.words = text.split_whitespace().map(String::from).collect();
        self.picked.clear();
        Ok(())
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.name.read(cx).value().to_string();
        if !text.is_empty() {
            self.notes.push(text);
            self.name.update(cx, |i, cx| i.set_value("", window, cx));
            cx.notify();
        }
    }

    fn pick(&mut self, i: usize, held: Modifiers) {
        match self.picked.first() {
            Some(&first) if held.shift => self.picked = (first.min(i)..=first.max(i)).collect(),
            _ if held.control => match self.picked.iter().position(|p| *p == i) {
                Some(at) => _ = self.picked.remove(at),
                None => self.picked.push(i),
            },
            _ => self.picked = vec![i],
        }
    }

    fn time_at(&self, x: Pixels) -> f32 {
        let b = self.strip.get();
        ((x - b.origin.x) / b.size.width * SECONDS).clamp(0., SECONDS)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.save = "saving";
        cx.notify();
        cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            _ = this.update(cx, |this, cx| {
                this.save = "saved";
                cx.notify();
            });
        })
        .detach();
    }
}

/// All this app needs to be driven.
#[cfg(feature = "pilot")]
fn pilot(window: &Window, cx: &mut Context<Demo>) {
    use gpui_pilot::serde_json::json;
    /// "0:04" or "4.5" in seconds.
    fn seconds(s: &str) -> Result<f32, String> {
        let (m, s) = s.split_once(':').unwrap_or(("0", s));
        match (m.parse::<f32>(), s.parse::<f32>()) {
            (Ok(m), Ok(s)) => Ok(m * 60. + s),
            _ => Err(format!("{s:?} is not a time such as 0:04")),
        }
    }
    gpui_pilot::Pilot::new(&cx.entity())
        .state(|app, _, _| {
            json!({
                "data": app.data,
                "notes": app.notes,
                "picked": app.picked.iter().map(|i| app.words[*i].as_str()).collect::<Vec<_>>(),
                "time": app.time.map(|t| [t.0, t.1]),
                "moves": app.moves,
                "save": app.save,
            })
        })
        .field("name", |app, _| Some(app.name.clone()))
        .field("password", |app, _| Some(app.password.clone()))
        .command("open", "Open a text file: {path}", |app, args, _, cx| {
            app.open(args["path"].as_str().ok_or("`path` is missing")?.into())?;
            cx.notify();
            Ok(json!({ "words": app.words.len() }))
        })
        .command(
            "select_words",
            "Select from one word to another: {from, to}",
            |app, args, _, cx| {
                let find = |k: &str| {
                    let word = args[k].as_str().ok_or(format!("`{k}` is missing"))?;
                    app.words
                        .iter()
                        .position(|w| w == word)
                        .ok_or(format!("no word {word:?}"))
                };
                let (from, to) = (find("from")?, find("to")?);
                app.picked = (from.min(to)..=from.max(to)).collect();
                cx.notify();
                Ok(json!({ "count": app.picked.len() }))
            },
        )
        .target("time", "A time on the strip: time:0:04", |app, at, _, _| {
            let (b, t) = (app.strip.get(), seconds(at)?);
            if t > SECONDS {
                return Err(format!("the strip ends at {SECONDS} s"));
            }
            Ok(point(b.origin.x + b.size.width * (t / SECONDS), b.center().y))
        })
        .serve(window, cx);
}

/// A second window.
struct About {
    thanks: usize,
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(16.)).bg(rgb(0xffffff)).child(
            Button::new("thank")
                .label(format!("Thanks: {}", self.thanks))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.thanks += 1;
                    cx.notify();
                }))
                .tag("button", "thank", format!("Thanks: {}", self.thanks)),
        )
    }
}

fn open_about(cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(260.), px(120.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("About".into()),
            ..Default::default()
        }),
        focus: !gpui_pilot::active(),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| About { thanks: 0 })).detach_and_log_err(cx);
}

/// What is carried when a note is dragged to the bin.
#[derive(Clone)]
struct Carried(usize);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("note")
    }
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = || div().flex().flex_none().items_center().gap(px(8.));
        let words = row().children(self.words.iter().enumerate().map(|(i, word)| {
            div()
                .id(("word", i))
                .px(px(4.))
                .rounded(px(4.))
                .when(self.picked.contains(&i), |s| s.bg(rgb(0xa8c7fa)))
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    this.pick(i, e.modifiers());
                    cx.notify();
                }))
                .child(word.clone())
                .tag("word", format!("word-{i}"), word.clone())
        }));
        let strip = {
            let (place, time) = (self.strip.clone(), self.time);
            div()
                .id("strip")
                .relative()
                .flex_none()
                .h(px(48.))
                .bg(rgb(0xe4e4ea))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        let t = this.time_at(e.position.x);
                        // Shift moves the end of what is already selected.
                        let from = this.time.filter(|_| e.modifiers.shift).map_or(t, |t| t.0);
                        (this.time, this.dragging, this.moves) = (Some((from, t)), true, 0);
                        cx.notify();
                    }),
                )
                .child(
                    canvas(
                        move |b, _, _| place.set(b),
                        move |b, (), window, _| {
                            let Some((from, to)) = time else { return };
                            let x = |t: f32| b.origin.x + b.size.width * (t / SECONDS);
                            let (x0, x1) = (x(from.min(to)), x(from.max(to)));
                            let area = Bounds::new(point(x0, b.origin.y), size(x1 - x0, b.size.height));
                            window.paint_quad(fill(area, rgb(0x6b9bf5)));
                        },
                    )
                    .size_full(),
                )
                .tag("strip", "strip", "10 seconds")
        };
        let notes =
            div()
                .id("notes")
                .h(px(110.))
                .flex_none()
                .overflow_y_scroll()
                .children(self.notes.iter().enumerate().map(|(i, note)| {
                    div()
                        .id(("note", i))
                        .h(px(28.))
                        .on_drag(Carried(i), |c, _, _, cx| cx.new(|_| c.clone()))
                        .child(note.clone())
                        .tag("note", format!("note-{i}"), note.clone())
                }));
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .bg(rgb(0xffffff))
            .text_color(rgb(0x202024))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.dragging && e.dragging() {
                    let to = this.time_at(e.position.x);
                    this.time = this.time.map(|t| (t.0, to));
                    this.moves += 1;
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .child(
                row()
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&self.name))
                            .tag("field", "name", "Note"),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .child(Input::new(&self.password))
                            .tag("field", "password", "Password"),
                    )
                    .child(
                        div()
                            .child(
                                Button::new("add")
                                    .label("Add")
                                    .on_click(cx.listener(|this, _, w, cx| this.add(w, cx))),
                            )
                            .tag("button", "add", "Add"),
                    )
                    .child(
                        div()
                            .child(
                                Button::new("save")
                                    .label("Save")
                                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                            )
                            .tag("button", "save", "Save"),
                    )
                    .child(div().child(self.save).tag("text", "status", self.save)),
            )
            .child(words)
            .child(strip)
            .child(notes)
            .child(
                div()
                    .id("bin")
                    .flex_none()
                    .p(px(8.))
                    .border_1()
                    .border_color(rgb(0xb0b0b8))
                    .drag_over::<Carried>(|s, _, _, _| s.bg(rgb(0xf5c6c6)))
                    .on_drop(cx.listener(|this, c: &Carried, _, cx| {
                        this.notes.remove(c.0);
                        cx.notify();
                    }))
                    .child("Drop a note here to delete it")
                    .tag("bin", "bin", "Drop a note here to delete it"),
            )
            .child(
                row()
                    .child(
                        Button::new("about")
                            .label("About")
                            .on_click(|_, _, cx| open_about(cx))
                            .tag("button", "about", "About"),
                    )
                    .child(
                        Button::new("cover")
                            .label("Cover")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.panel = !this.panel;
                                cx.notify();
                            }))
                            .tag("button", "cover", "Cover"),
                    ),
            )
            .when(self.panel, |s| {
                s.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .h(px(150.))
                        .occlude()
                        .bg(rgba(0x20202480)),
                )
            })
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut data = PathBuf::from(".");
    while let Some(a) = args.next() {
        if a == "--data" {
            data = args.next().expect("--data needs a folder").into();
        }
    }
    println!("data folder: {}", data.display());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(760.), px(420.)),
                    cx,
                ))),
                // Driven by an agent, it doesn't take the keyboard from the user.
                focus: !gpui_pilot::active(),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    let mut demo = Demo::new(data.clone(), window, cx);
                    if let Err(e) = demo.open(data.join("words.txt")) {
                        eprintln!("{e}");
                    }
                    demo
                })
            })
            .detach_and_log_err(cx);
        });
}
