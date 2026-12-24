//! Native settings and recovery paths, including isolated automation profiles and portable installs.
//! The settings folder rule itself is the engine's (`designcraft_engine::profile`), which
//! `designcraft-cli mcp` shares to find the agent settings and the open window.

use std::ffi::OsString;
use std::path::PathBuf;

pub(crate) use designcraft_engine::profile::PORTABLE_MARKER;

/// The settings folder. A nightly profile replaces every data root at once: settings, logs, GPU
/// state and recovery all live under it, so the `craft-nightly` fence covers the whole of
/// Nightly's user state (the engine's `Prefs`, `ui.json` and `recovery` included).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(root) = craft_nightly::current_root() {
        return Some(root.to_path_buf());
    }
    designcraft_engine::profile::settings_dir()
}

/// The data folder of a portable install that could not be used because it is not writable, for
/// the start-up warning. None when `DESIGNCRAFT_CONFIG_DIR` is set: the portable folder is not
/// wanted then.
pub fn unwritable_portable_dir() -> Option<PathBuf> {
    designcraft_engine::profile::unwritable_portable_dir()
}

pub fn recovery_dir() -> Option<PathBuf> {
    if let Some(root) = craft_nightly::current_root() {
        // Recovery stays inside the profile, including the per-run folder's lock.
        return own_run(root.join("Recovery"));
    }
    recovery_dir_with(designcraft_engine::profile::root(), designcraft_engine::recovery::default_dir).and_then(own_run)
}

/// This run's folder in the recovery folder `root`. A second running DesignCraft has its own, so
/// neither writes over the other's documents nor takes them for a crash's.
fn own_run(root: PathBuf) -> Option<PathBuf> {
    match designcraft_engine::recovery::run_dir(&root) {
        Ok(dir) => Some(dir),
        Err(e) => {
            log::warn!("recovery is unavailable because this run cannot be isolated: {e}");
            None
        }
    }
}

fn recovery_dir_with(root: Option<OsString>, default: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    match root {
        Some(root) => (!root.is_empty()).then(|| PathBuf::from(root).join("Recovery")),
        None => default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use designcraft_engine::profile::root_with;
    use std::path::Path;

    fn environment(key: &str) -> Option<OsString> {
        match key {
            "HOME" => Some("/user".into()),
            "APPDATA" => Some("/roaming".into()),
            "XDG_CONFIG_HOME" => Some("/xdg-config".into()),
            _ => None,
        }
    }

    #[test]
    fn isolated_profile_overrides_recovery() {
        assert_eq!(recovery_dir_with(Some("/isolated".into()), || Some("/user/recovery".into())), Some(PathBuf::from("/isolated/Recovery")));
    }

    #[test]
    fn empty_override_never_reads_or_writes_the_default_recovery() {
        assert_eq!(recovery_dir_with(Some(OsString::new()), || Some("/user/recovery".into())), None);
    }

    /// A folder standing in for the executable's; `marker` puts `portable.txt` in it, or not.
    fn install(name: &str, marker: impl FnOnce(&Path)) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("designcraft-app-profile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        marker(&dir.join(PORTABLE_MARKER));
        dir
    }

    #[test]
    fn portable_marker_keeps_recovery_next_to_the_executable() {
        let exe = install("portable", |marker| std::fs::write(marker, "").unwrap());
        assert_eq!(
            recovery_dir_with(root_with(environment, Some(&exe)), || Some("/user/recovery".into())),
            Some(exe.join("DesignCraftData/Recovery"))
        );
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn without_a_marker_file_the_platform_recovery_stays() {
        let plain = install("plain", |_| {});
        assert_eq!(recovery_dir_with(root_with(environment, Some(&plain)), || Some("/existing/recovery".into())), Some("/existing/recovery".into()));
        assert_eq!(recovery_dir_with(None, || Some("/existing/recovery".into())), Some("/existing/recovery".into()));
        let _ = std::fs::remove_dir_all(&plain);
    }

    #[test]
    fn isolated_profile_wins_over_a_portable_install_for_recovery() {
        let exe = install("override", |marker| std::fs::write(marker, "").unwrap());
        let isolated = |key: &str| if key == "DESIGNCRAFT_CONFIG_DIR" { Some("/isolated".into()) } else { environment(key) };
        assert_eq!(recovery_dir_with(root_with(isolated, Some(&exe)), || None), Some("/isolated/Recovery".into()));
        let empty = |key: &str| if key == "DESIGNCRAFT_CONFIG_DIR" { Some(OsString::new()) } else { environment(key) };
        assert_eq!(recovery_dir_with(root_with(empty, Some(&exe)), || Some("/user/recovery".into())), None);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn a_run_has_its_own_recovery_folder_when_one_can_be_made() {
        let dir = std::env::temp_dir().join(format!("designcraft-profile-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("Recovery");
        assert_eq!(own_run(root.clone()).as_deref().and_then(|dir| dir.parent()), Some(root.as_path()));
        // Failure must not fall back to the shared root.
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, "a file where the folder should be").unwrap();
        assert_eq!(own_run(blocked.join("Recovery")), None, "isolation failure must not select the shared root");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_exhausted_run_namespace_never_falls_back_to_shared_recovery() {
        let root = std::env::temp_dir().join(format!("designcraft-profile-exhausted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for n in 0..64 {
            std::fs::create_dir(root.join(format!("run-{}-{n}", std::process::id()))).unwrap();
        }
        assert_eq!(own_run(root.clone()), None, "a shared root would restore inter-process UID collisions");
        let _ = std::fs::remove_dir_all(&root);
    }
}
