//! A window's picture as a PNG file, and its title.

use gpui::Window;
use std::path::Path;

/// Saves what the window shows; its size in pixels. GPUI draws it anew, so it
/// may be covered or minimized. GPUI can't do this on Linux yet.
pub fn save(window: &Window, path: &Path) -> Result<(u32, u32), String> {
    let img = window
        .render_to_image()
        .map_err(|e| format!("GPUI could not make the picture: {e}; use snapshot to see what the window shows"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    img.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(img.dimensions())
}

/// GPUI 0.3 doesn't tell the title on Windows, so this asks the system.
#[cfg(windows)]
pub fn title(window: &Window) -> String {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowTextW};
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else {
        return String::new();
    };
    let mut text = [0u16; 512];
    let n = unsafe { GetWindowTextW(HWND(h.hwnd.get() as *mut _), &mut text) };
    String::from_utf16_lossy(&text[..n.max(0) as usize])
}

#[cfg(not(windows))]
pub fn title(window: &Window) -> String {
    window.window_title()
}
