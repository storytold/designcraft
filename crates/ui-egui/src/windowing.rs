//! Choose the event loop before winit connects and consumes WAYLAND_SOCKET.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayChoice {
    /// Let winit select the display without retrying.
    Default,
    /// Force the X11 event loop.
    X11,
    /// Both displays are advertised and the user has not selected either.
    WaylandThenX11,
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn is_wayland(wayland_display: Option<&str>, session_type: Option<&str>) -> bool {
    wayland_display.is_some_and(|d| !d.is_empty()) && !session_type.is_some_and(|t| t.eq_ignore_ascii_case("x11"))
}

#[cfg(target_os = "linux")]
fn choose(display: Option<&str>, endpoint: Option<&str>, session: Option<&str>, request_x11: bool, request_wayland: bool) -> DisplayChoice {
    // A nested Wayland compositor can run inside an X11 session. Let winit use it
    // when explicitly requested, retaining its X11 default if there is no endpoint.
    if request_wayland || display.is_none_or(str::is_empty) {
        DisplayChoice::Default
    } else if request_x11 || !is_wayland(endpoint, session) {
        DisplayChoice::X11
    } else {
        DisplayChoice::WaylandThenX11
    }
}

pub fn display_choice() -> DisplayChoice {
    #[cfg(target_os = "linux")]
    {
        let endpoint = std::env::var("WAYLAND_DISPLAY").ok().filter(|d| !d.is_empty()).or_else(|| std::env::var("WAYLAND_SOCKET").ok());
        choose(
            std::env::var("DISPLAY").ok().as_deref(),
            endpoint.as_deref(),
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var("DESIGNCRAFT_X11").as_deref() == Ok("1"),
            std::env::var_os("DESIGNCRAFT_WAYLAND").is_some(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        #[cfg(all(unix, not(target_os = "macos")))]
        if std::env::var_os("DISPLAY").is_some() && std::env::var_os("DESIGNCRAFT_WAYLAND").is_none() {
            return DisplayChoice::X11;
        }
        DisplayChoice::Default
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn wayland_desktops_prefer_native_windows_but_can_request_xwayland() {
        let pick = |x, w| choose(Some(":0"), Some("wayland-0"), None, x, w);
        assert_eq!(pick(false, false), DisplayChoice::WaylandThenX11);
        assert_eq!(pick(true, false), DisplayChoice::X11);
        assert_eq!(pick(true, true), DisplayChoice::Default);
        assert_eq!(pick(false, true), DisplayChoice::Default);
    }

    #[test]
    fn overrides_cannot_select_an_absent_display() {
        // With no Wayland endpoint the unforced winit event loop still opens X11.
        assert_eq!(choose(Some(":0"), None, None, false, true), DisplayChoice::Default);
        assert_eq!(choose(Some(":0"), None, None, false, false), DisplayChoice::X11);
        for display in [None, Some("")] {
            assert_eq!(choose(display, Some("wayland-0"), None, true, false), DisplayChoice::Default);
            assert_eq!(choose(display, Some("wayland-0"), None, false, false), DisplayChoice::Default);
        }
    }

    #[test]
    fn explicit_wayland_allows_a_nested_compositor_in_an_x11_session() {
        let nested = |request| choose(Some(":0"), Some("wayland-1"), Some("x11"), false, request);
        assert_eq!(nested(false), DisplayChoice::X11);
        assert_eq!(nested(true), DisplayChoice::Default);
    }
}
