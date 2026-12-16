//! The event loop and the cursor faces must agree on which display owns the window.

/// On Linux let winit prefer Wayland when both displays are available. An explicit
/// X11 request needs a real DISPLAY, and the existing Wayland override takes precedence.
#[cfg(target_os = "linux")]
fn use_x11(display: Option<&str>, wayland: bool, request_x11: bool, request_wayland: bool) -> bool {
    display.is_some_and(|d| !d.is_empty()) && (!wayland || (request_x11 && !request_wayland))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn is_wayland(wayland_display: Option<&str>, session_type: Option<&str>) -> bool {
    wayland_display.is_some_and(|d| !d.is_empty()) && !session_type.is_some_and(|t| t.eq_ignore_ascii_case("x11"))
}

pub(crate) fn wayland_session() -> bool {
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var("WAYLAND_DISPLAY").ok().filter(|d| !d.is_empty()).or_else(|| std::env::var("WAYLAND_SOCKET").ok());
        is_wayland(display.as_deref(), std::env::var("XDG_SESSION_TYPE").ok().as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Whether to select the X11 event loop and use OS cursor faces.
pub fn x11() -> bool {
    #[cfg(target_os = "linux")]
    {
        use_x11(
            std::env::var("DISPLAY").ok().as_deref(),
            wayland_session(),
            std::env::var("DESIGNCRAFT_X11").as_deref() == Ok("1"),
            std::env::var_os("DESIGNCRAFT_WAYLAND").is_some(),
        )
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        std::env::var_os("DISPLAY").is_some() && std::env::var_os("DESIGNCRAFT_WAYLAND").is_none()
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        false
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn wayland_desktops_prefer_native_windows_but_can_request_xwayland() {
        let both = Some(":0");
        assert!(!use_x11(both, true, false, false));
        assert!(use_x11(both, true, true, false));
        assert!(!use_x11(both, true, true, true));
    }

    #[test]
    fn overrides_cannot_select_an_absent_display() {
        assert!(use_x11(Some(":0"), false, false, true));
        assert!(!use_x11(None, true, true, false));
        assert!(!use_x11(Some(""), true, true, false));
    }
}
