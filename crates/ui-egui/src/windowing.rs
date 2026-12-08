//! Which windowing system owns the window, decided from the environment before the window exists.
//!
//! A Wayland session runs the window through XWayland when an X display is there, unless the user asked
//! for native Wayland, so `XDG_SESSION_TYPE` and `WAYLAND_DISPLAY` describe the session, not the window: the event loop and
//! the cursor faces both need the toolkit that really drew it, and they must answer the same way.

/// Whether the window is an X11 one: an X display is there and native Wayland was not asked for
/// (`DESIGNCRAFT_WAYLAND=1`). The X11 event loop is chosen on this answer, and so are the OS cursor
/// faces, which the X11 server moves itself; a painted glyph moves only when a frame is presented.
pub fn x11() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("DISPLAY").is_some() && std::env::var_os("DESIGNCRAFT_WAYLAND").is_none()
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        false
    }
}
