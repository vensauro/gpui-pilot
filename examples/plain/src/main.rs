//! A counter and a text field written on GPUI alone, without a component library.

use gpui::*;
use gpui_pilot::Tag;
use std::ops::Range;

/// The least a text field can be: it only knows its end.
struct Field {
    text: String,
    focus: FocusHandle,
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.text.encode_utf16().skip(range.start).take(range.len()).collect();
        Some(String::from_utf16_lossy(&units))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.text.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if range.is_some_and(|r| r.start == 0) {
            self.text.clear();
        }
        self.text.push_str(text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range, text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (this, focus) = (cx.entity(), self.focus.clone());
        div()
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
            )
            .relative()
            .w(px(240.))
            .h(px(28.))
            .border_1()
            .child(self.text.clone())
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, this), cx);
                    },
                )
                .absolute()
                .size_full(),
            )
            .tag("field", "text", self.text.clone())
    }
}

struct Plain {
    count: i32,
    text: Entity<Field>,
}

impl Render for Plain {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = format!("Clicked {} times", self.count);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .p(px(16.))
            .bg(rgb(0xffffff))
            .child(self.text.clone())
            .child(
                div()
                    .id("more")
                    .p(px(6.))
                    .bg(rgb(0xdadae2))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.count += 1;
                        cx.notify();
                    }))
                    .child("More")
                    .tag("button", "more", "More"),
            )
            .child(div().child(count.clone()).tag("text", "count", count))
    }
}

fn main() {
    gpui_platform::application().run(|cx| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(360.), px(200.)),
                cx,
            ))),
            focus: !gpui_pilot::active(),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let text = cx.new(|cx| Field {
                text: String::new(),
                focus: cx.focus_handle(),
            });
            let view = cx.new(|_| Plain { count: 0, text });
            #[cfg(feature = "pilot")]
            gpui_pilot::Pilot::new(&view)
                .state(|app, _, _| gpui_pilot::serde_json::json!({ "count": app.count }))
                .field("text", |app, _| Some(app.text.clone()))
                .serve(window, cx);
            view
        })
        .detach_and_log_err(cx);
    });
}
