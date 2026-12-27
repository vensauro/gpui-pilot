//! Lets agents and scripts drive a running GPUI app, from inside the app.
//!
//! Two things go in the app:
//!
//! - [`Tag::tag`] on the elements worth seeing or clicking. It does nothing
//!   unless the `server` feature is on, so it needs no `cfg` around it.
//! - `Pilot` (only with the `server` feature), which opens a control port on
//!   127.0.0.1 and says what the app's state, text fields and own commands are.
//!
//! ```ignore
//! #[cfg(feature = "pilot")] // pilot = ["gpui-pilot/server"]
//! gpui_pilot::Pilot::new(&view)
//!     .state(|app, _, _| json!({ "screen": app.screen }))
//!     .field("search", |app, _| Some(app.search.clone()))
//!     .command("import", "Import a file: {path}", |app, args, window, cx| {
//!         app.import(args["path"].as_str().ok_or("`path` is missing")?, window, cx);
//!         Ok(json!({}))
//!     })
//!     .serve(window, cx);
//! ```
//!
//! The port only opens when `GPUI_PILOT_PORT` is set, as the MCP server does.

use gpui::{ParentElement, SharedString};

#[cfg(all(feature = "server", not(debug_assertions), not(feature = "allow-release")))]
compile_error!(
    "gpui-pilot's `server` feature lets any local program control the app, so it is refused in builds \
     without debug assertions. If this build never leaves your machine, enable `allow-release`."
);

#[cfg(feature = "server")]
mod input;
#[cfg(feature = "server")]
mod screenshot;
#[cfg(feature = "server")]
mod server;
#[cfg(feature = "server")]
mod tags;

#[cfg(feature = "server")]
pub use serde_json;
#[cfg(feature = "server")]
pub use server::Pilot;

/// The environment variable with the port to listen on.
pub const PORT_VAR: &str = "GPUI_PILOT_PORT";

/// Whether this run is being driven. Lets an app open its window without
/// taking the focus (`WindowOptions { focus: !gpui_pilot::active(), .. }`).
pub fn active() -> bool {
    cfg!(feature = "server") && std::env::var_os(PORT_VAR).is_some()
}

/// Makes an element known to whoever drives the app.
pub trait Tag: ParentElement + Sized {
    /// `kind` is a word such as "button" or "text", `id` is what to click it
    /// by (it may be empty), and `label` is what it says.
    fn tag(self, kind: &'static str, id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        #[cfg(feature = "server")]
        return self.child(tags::marker(kind, id.into(), label.into()));
        #[cfg(not(feature = "server"))]
        {
            let _ = (kind, id, label);
            self
        }
    }
}

impl<T: ParentElement + Sized> Tag for T {}
