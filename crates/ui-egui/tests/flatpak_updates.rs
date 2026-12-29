//! Release and source Flatpaks must allow release checks and host update helpers.
fn finish_args(manifest: &str) -> Vec<&str> {
    manifest
        .split("finish-args:")
        .nth(1)
        .unwrap_or_default()
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with(' ') || line.starts_with('#'))
        .filter_map(|line| line.trim().strip_prefix("- "))
        .map(|arg| arg.trim_matches(['\'', '"']))
        .collect()
}

#[test]
fn flatpak_update_permissions() {
    let manifests = [
        include_str!("../../../packaging/linux/flatpak/ai.storyteller.designcraft.bundle.yml"),
        include_str!("../../../packaging/linux/flatpak/ai.storyteller.designcraft.yml"),
    ];
    let args = manifests.map(finish_args);
    assert_eq!(args[0], args[1], "source and release permissions must agree");
    for permissions in args {
        for required in ["--share=network", "--talk-name=org.freedesktop.Flatpak"] {
            assert!(permissions.contains(&required), "missing update permission: {required}");
        }
    }
}

/// Without the cursor-shape protocol winit loads the pointer from an Xcursor theme, and the
/// runtime has none: the sandbox must search the host's themes or the pointer is invisible.
#[test]
fn flatpak_searches_host_cursor_themes() {
    let manifests = [
        include_str!("../../../packaging/linux/flatpak/ai.storyteller.designcraft.bundle.yml"),
        include_str!("../../../packaging/linux/flatpak/ai.storyteller.designcraft.yml"),
    ];
    for permissions in manifests.map(finish_args) {
        let path = permissions.iter().find_map(|arg| arg.strip_prefix("--env=XCURSOR_PATH=")).unwrap_or_default();
        let dirs: Vec<&str> = path.split(':').collect();
        for host in ["/run/host/share/icons", "/run/host/user-share/icons"] {
            assert!(dirs.contains(&host), "XCURSOR_PATH misses the host's themes in {host}");
        }
    }
}
