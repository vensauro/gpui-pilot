//! The tagged elements, and where they are.

use gpui::{
    App, Bounds, Hitbox, HitboxBehavior, IntoElement, Pixels, Point, SharedString, Styled, Window, canvas, point, px,
};
use serde_json::{Value, json};
use std::cell::RefCell;

pub struct Tagged {
    pub kind: &'static str,
    pub id: SharedString,
    pub label: SharedString,
    pub bounds: Bounds<Pixels>,
    /// The part not clipped away; empty when scrolled out of view.
    pub shown: Bounds<Pixels>,
    /// Tells whether something is in front.
    pub hitbox: Option<Hitbox>,
}

impl Tagged {
    /// Why a press at this point would not reach the element, if it wouldn't.
    pub fn blocked(&self, at: Point<Pixels>, window: &Window) -> Option<&'static str> {
        let covered = self.bounds.contains(&at) && self.hitbox.as_ref().is_some_and(|h| !h.is_hovered_at(at, window));
        covered.then_some("is covered by something in front of it")
    }

    pub fn visible(&self) -> bool {
        self.shown.size.width > px(0.) && self.shown.size.height > px(0.)
    }
}

thread_local! {
    /// Only there while `collect` draws, so ordinary frames record nothing.
    static FOUND: RefCell<Option<Vec<Tagged>>> = const { RefCell::new(None) };
}

/// Fills its parent without drawing anything, and records where it is.
pub fn marker(kind: &'static str, id: SharedString, label: SharedString) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let shown = window.content_mask().bounds.intersect(&bounds);
            FOUND.with_borrow_mut(|found| {
                if let Some(found) = found {
                    found.push(Tagged {
                        kind,
                        id,
                        label,
                        bounds,
                        shown,
                        hitbox: Some(window.insert_hitbox(bounds, HitboxBehavior::Normal)),
                    });
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Draws the window anew, cached views included, and returns its tags. It
/// works for a minimized window too, which gets no frames of its own.
pub fn collect(window: &mut Window, cx: &mut App) -> Vec<Tagged> {
    FOUND.set(Some(Vec::new()));
    window.refresh();
    window.draw(cx).clear(cx);
    FOUND.take().unwrap_or_default()
}

/// A number of pixels from a request.
pub fn number(v: &Value) -> Option<Pixels> {
    v.as_f64().map(|n| px(n as f32))
}

/// The element with this id and the point it stands for, `offset` from its top left or else in
/// the middle of its visible part. None if there is no such element.
pub fn locate<'a>(
    tags: &'a [Tagged],
    id: &str,
    offset: (Option<Pixels>, Option<Pixels>),
) -> Result<Option<(&'a Tagged, Point<Pixels>)>, String> {
    let mut same = tags.iter().filter(|t| t.id == id).peekable();
    if same.peek().is_none() {
        return Ok(None);
    }
    let Some(tag) = same.find(|t| t.visible()) else {
        return Err(format!("{id:?} is scrolled out of view; scroll to it first"));
    };
    let middle = tag.shown.center();
    let at = point(
        offset.0.map_or(middle.x, |x| tag.bounds.origin.x + x),
        offset.1.map_or(middle.y, |y| tag.bounds.origin.y + y),
    );
    Ok(Some((tag, at)))
}

pub fn to_json(tags: &[Tagged], all: bool) -> Value {
    let round = |p: Pixels| f32::from(p).round();
    tags.iter()
        .filter(|t| all || t.visible())
        .map(|t| {
            let mut e = json!({
                "kind": t.kind,
                "label": t.label.as_ref(),
                "x": round(t.bounds.origin.x),
                "y": round(t.bounds.origin.y),
                "w": round(t.bounds.size.width),
                "h": round(t.bounds.size.height),
            });
            if !t.id.is_empty() {
                e["id"] = json!(t.id.as_ref());
            }
            if !t.visible() {
                e["hidden"] = json!(true);
            }
            e
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn tag(id: &'static str, x: f32, shown_w: f32) -> Tagged {
        let origin = point(px(x), px(0.));
        Tagged {
            kind: "button",
            hitbox: None,
            id: id.into(),
            label: "".into(),
            bounds: Bounds::new(origin, size(px(100.), px(20.))),
            shown: Bounds::new(origin, size(px(shown_w), px(20.))),
        }
    }

    fn spot(
        tags: &[Tagged],
        id: &str,
        offset: (Option<Pixels>, Option<Pixels>),
    ) -> Result<Option<Point<Pixels>>, String> {
        locate(tags, id, offset).map(|found| found.map(|(_, at)| at))
    }

    #[test]
    fn points_at_the_visible_part() {
        let tags = [tag("a", 0., 40.)];
        assert_eq!(spot(&tags, "a", (None, None)), Ok(Some(point(px(20.), px(10.)))));
        assert_eq!(spot(&tags, "a", (Some(px(5.)), None)), Ok(Some(point(px(5.), px(10.)))));
        assert_eq!(spot(&tags, "b", (None, None)), Ok(None));
    }

    #[test]
    fn prefers_the_visible_one_and_refuses_hidden_ones() {
        let tags = [tag("a", 0., 0.), tag("a", 200., 100.), tag("b", 0., 0.)];
        assert_eq!(spot(&tags, "a", (None, None)), Ok(Some(point(px(250.), px(10.)))));
        assert!(spot(&tags, "b", (None, None)).unwrap_err().contains("out of view"));
        assert_eq!(to_json(&tags, false).as_array().unwrap().len(), 1);
        assert_eq!(to_json(&tags, true).as_array().unwrap().len(), 3);
    }
}
