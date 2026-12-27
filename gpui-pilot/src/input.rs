//! Mouse and keyboard input, sent to the window's own event handling. The
//! system's pointer, keyboard and clipboard are not involved.

use crate::tags;
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent,
    Window,
};
use serde_json::Value;
use std::time::Duration;

/// How long to wait for a frame before drawing one ourselves: a minimized
/// window gets none.
const FRAME_WAIT: Duration = Duration::from_millis(250);

pub fn in_window<R>(
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> Result<R, String> {
    cx.update_window(win, |_, window, cx| f(window, cx))
        .map_err(|e| format!("the window is closed: {e}"))
}

/// Waits until the window has drawn what the last input changed.
pub async fn next_frame(win: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    let (tx, rx) = async_channel::bounded::<bool>(2);
    let drawn = tx.clone();
    in_window(win, cx, |window, _| {
        // Runs just before the frame is drawn, on this same thread, so the
        // answer is only received after it.
        window.on_next_frame(move |_, _| _ = drawn.try_send(true));
        window.refresh();
    })?;
    let timer = cx.background_executor().timer(FRAME_WAIT);
    let _timeout = cx.background_executor().spawn(async move {
        timer.await;
        _ = tx.try_send(false);
    });
    if rx.recv().await != Ok(true) {
        in_window(win, cx, |window, cx| window.draw(cx).clear(cx))?;
    }
    Ok(())
}

/// Reads `"modifiers": ["ctrl", "shift"]`, or the same as "ctrl-shift".
pub fn modifiers(v: &Value) -> Result<Modifiers, String> {
    let names: Vec<&str> = match v {
        Value::Null => Vec::new(),
        Value::String(s) => s.split(['-', '+', ' ']).filter(|s| !s.is_empty()).collect(),
        Value::Array(a) => a.iter().map(|m| m.as_str().unwrap_or("?")).collect(),
        _ => return Err("`modifiers` is a list, e.g. [\"ctrl\", \"shift\"]".into()),
    };
    let mut m = Modifiers::default();
    for name in names {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => m.control = true,
            "shift" => m.shift = true,
            "alt" => m.alt = true,
            "cmd" | "super" | "win" => m.platform = true,
            _ => {
                return Err(format!(
                    "no modifier {name:?}; there are ctrl, shift, alt and cmd (or win)"
                ));
            }
        }
    }
    Ok(m)
}

pub fn button(v: &Value) -> Result<MouseButton, String> {
    match v.as_str() {
        None | Some("left") => Ok(MouseButton::Left),
        Some("right") => Ok(MouseButton::Right),
        Some("middle") => Ok(MouseButton::Middle),
        Some(b) => Err(format!("no mouse button {b:?}; there are left, right and middle")),
    }
}

/// Sends one event, then waits for the frame it leads to.
async fn send(event: PlatformInput, win: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    in_window(win, cx, |window, cx| _ = window.dispatch_event(event, cx))?;
    next_frame(win, cx).await
}

/// Presses or releases modifier keys, as a keyboard would before other input.
async fn hold(modifiers: Modifiers, win: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    in_window(win, cx, |window, cx| {
        if window.modifiers() != modifiers {
            let capslock = window.capslock();
            let changed = ModifiersChangedEvent { modifiers, capslock };
            window.dispatch_event(PlatformInput::ModifiersChanged(changed), cx);
        }
    })
}

pub async fn hover(
    at: Point<Pixels>,
    modifiers: Modifiers,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let moved = MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers,
    };
    send(PlatformInput::MouseMove(moved), win, cx).await
}

pub async fn click(
    at: Point<Pixels>,
    button: MouseButton,
    count: usize,
    modifiers: Modifiers,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    hold(modifiers, win, cx).await?;
    hover(at, modifiers, win, cx).await?;
    for click_count in 1..=count {
        let down = MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count,
            first_mouse: false,
        };
        send(PlatformInput::MouseDown(down), win, cx).await?;
        let up = MouseUpEvent {
            button,
            position: at,
            modifiers,
            click_count,
        };
        send(PlatformInput::MouseUp(up), win, cx).await?;
    }
    hold(Modifiers::default(), win, cx).await
}

/// Presses at `from`, moves in `steps` equal parts with a frame after each,
/// and lets go at `to`.
pub async fn drag(
    (from, to): (Point<Pixels>, Point<Pixels>),
    steps: usize,
    pause: Duration,
    button: MouseButton,
    modifiers: Modifiers,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    hold(modifiers, win, cx).await?;
    hover(from, modifiers, win, cx).await?;
    let down = MouseDownEvent {
        button,
        position: from,
        modifiers,
        click_count: 1,
        first_mouse: false,
    };
    send(PlatformInput::MouseDown(down), win, cx).await?;
    for position in path(from, to, steps) {
        if !pause.is_zero() {
            cx.background_executor().timer(pause).await;
        }
        let moved = MouseMoveEvent {
            position,
            pressed_button: Some(button),
            modifiers,
        };
        send(PlatformInput::MouseMove(moved), win, cx).await?;
    }
    let up = MouseUpEvent {
        button,
        position: to,
        modifiers,
        click_count: 1,
    };
    send(PlatformInput::MouseUp(up), win, cx).await?;
    hold(Modifiers::default(), win, cx).await
}

fn path(from: Point<Pixels>, to: Point<Pixels>, steps: usize) -> impl Iterator<Item = Point<Pixels>> {
    let steps = steps.max(1);
    (1..=steps).map(move |i| {
        if i == steps {
            to
        } else {
            from + (to - from) * (i as f32 / steps as f32)
        }
    })
}

pub async fn scroll(
    at: Point<Pixels>,
    by: Point<Pixels>,
    modifiers: Modifiers,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    hold(modifiers, win, cx).await?;
    hover(at, modifiers, win, cx).await?;
    let scroll = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(by),
        modifiers,
        touch_phase: Default::default(),
        source: Default::default(),
    };
    send(PlatformInput::Scroll(scroll), win, cx).await?;
    hold(Modifiers::default(), win, cx).await
}

/// Presses keys one after the other, e.g. "ctrl-a backspace".
pub async fn keys(keys: &str, win: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    let os = cx.update(|cx| cx.platform_info().os);
    let strokes = keys
        .split_whitespace()
        .map(|k| Keystroke::parse_with_os(k, os).map_err(|e| format!("{k}: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    for stroke in strokes {
        hold(stroke.modifiers, win, cx).await?;
        in_window(win, cx, |window, cx| _ = press(stroke, window, cx))?;
        next_frame(win, cx).await?;
        hold(Modifiers::default(), win, cx).await?;
    }
    Ok(())
}

/// Types into whatever has the focus, a key at a time, as a person would.
pub async fn text(text: &str, win: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    // Enter and Tab may move the focus, which takes a frame.
    for part in text.split_inclusive(['\n', '\t']) {
        in_window(win, cx, |window, cx| {
            for c in part.chars().filter(|c| *c != '\r') {
                if !press(typed(c), window, cx) && !matches!(c, '\n' | '\t') {
                    return Err("no text field has the focus; click one or pass `field`".to_string());
                }
            }
            Ok(())
        })??;
        next_frame(win, cx).await?;
    }
    Ok(())
}

fn typed(c: char) -> Keystroke {
    let key = match c {
        '\n' => "enter".into(),
        '\t' => "tab".into(),
        ' ' => "space".into(),
        c => c.to_lowercase().to_string(),
    };
    let modifiers = Modifiers {
        shift: c.is_uppercase(),
        ..Default::default()
    };
    Keystroke {
        modifiers,
        key,
        key_char: (!c.is_control()).then(|| c.to_string()),
    }
}

/// Presses and releases one key. False if nothing in the window took it.
fn press(stroke: Keystroke, window: &mut Window, cx: &mut App) -> bool {
    let taken = if matches!(stroke.key.as_str(), "enter" | "tab") {
        // `dispatch_keystroke` would type these as text when nothing handles
        // them, which a real keyboard doesn't do.
        let down = KeyDownEvent {
            keystroke: stroke.clone(),
            is_held: false,
            prefer_character_input: false,
        };
        !window.dispatch_event(PlatformInput::KeyDown(down), cx).propagate
    } else {
        window.dispatch_keystroke(stroke.clone(), cx)
    };
    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: stroke }), cx);
    taken
}

/// Where a request points: `id` is an element (`x` and `y` then count from its
/// top left), or an app target; without it `x` and `y` are window pixels.
pub enum Target<'a> {
    Window(Point<Pixels>),
    Named(&'a str, (Option<Pixels>, Option<Pixels>)),
}

impl<'a> Target<'a> {
    pub fn read(v: &'a Value) -> Result<Self, String> {
        let offset = (tags::number(&v["x"]), tags::number(&v["y"]));
        match (v.as_str().or(v["id"].as_str()), offset) {
            (Some(id), offset) => Ok(Target::Named(id, offset)),
            (None, (Some(x), Some(y))) => Ok(Target::Window(gpui::point(x, y))),
            _ => Err("say where: `id` (from snapshot), or `x` and `y`".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};
    use serde_json::json;

    #[test]
    fn reads_modifiers() {
        let m = modifiers(&json!(["ctrl", "Shift"])).unwrap();
        assert!(m.control && m.shift && !m.alt && !m.platform);
        assert_eq!(modifiers(&json!("ctrl-shift")).unwrap(), m);
        assert_eq!(modifiers(&Value::Null).unwrap(), Modifiers::default());
        assert!(modifiers(&json!(["hyper"])).is_err());
        assert!(modifiers(&json!(3)).is_err());
    }

    #[test]
    fn drags_end_exactly_there() {
        let (from, to) = (point(px(0.), px(10.)), point(px(100.), px(10.)));
        let all: Vec<_> = path(from, to, 4).collect();
        assert_eq!(all.len(), 4);
        assert_eq!(all[0], point(px(25.), px(10.)));
        assert_eq!(all[3], to);
        assert_eq!(path(from, to, 0).collect::<Vec<_>>(), [to]);
    }

    #[test]
    fn types_capitals_with_shift() {
        let a = typed('Ã');
        assert_eq!(
            (a.key.as_str(), a.key_char.as_deref(), a.modifiers.shift),
            ("ã", Some("Ã"), true)
        );
        assert_eq!(typed('\n').key, "enter");
        assert_eq!(typed('\n').key_char, None);
        assert_eq!(typed(' ').key_char.as_deref(), Some(" "));
    }

    #[test]
    fn reads_targets() {
        assert!(matches!(
            Target::read(&json!("a")),
            Ok(Target::Named("a", (None, None)))
        ));
        assert!(matches!(
            Target::read(&json!({ "id": "a", "x": 3 })),
            Ok(Target::Named("a", (Some(_), None)))
        ));
        assert!(matches!(
            Target::read(&json!({ "x": 3, "y": 4 })),
            Ok(Target::Window(_))
        ));
        assert!(Target::read(&json!({ "x": 3 })).is_err());
    }
}
