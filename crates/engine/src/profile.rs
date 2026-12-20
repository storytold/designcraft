//! Where DesignCraft keeps its settings: the platform's settings folder, `DESIGNCRAFT_CONFIG_DIR`,
//! or a portable install's data folder. The desktop app keeps its preferences there, and
//! `designcraft-cli mcp` reads the agent settings and the open window's connection file from the
//! same folder, so both must agree on it. A Nightly profile replaces the folder in the desktop app
//! (`craft-nightly`); the ArtCraft Launcher doesn't list Nightly for agents.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A file with this name next to the executable makes the install portable: settings, logs and
/// recovery data are kept in [`PORTABLE_DATA_DIR`] beside it. The Windows portable zip ships one.
pub const PORTABLE_MARKER: &str = "portable.txt";
const PORTABLE_DATA_DIR: &str = "DesignCraftData";

/// The settings folder of a Stable install; `None` when there is none (`DESIGNCRAFT_CONFIG_DIR`
/// set empty, or no home folder).
pub fn settings_dir() -> Option<PathBuf> {
    config_dir_with(std::env::consts::OS, |key| std::env::var_os(key), executable_dir().as_deref())
}

/// Name DesignCraft's own fonts folder, `<settings>/Fonts`, where the fonts installed for
/// DesignCraft alone go; called at start, before the fonts are first scanned. The desktop app
/// passes its settings folder (a Nightly profile's own), `designcraft-cli` [`settings_dir`]. The
/// folder isn't created here (Type › Open App Fonts Folder… makes it). Isolated runs
/// (`DESIGNCRAFT_NO_PREFS`) and the browser have none.
pub fn use_settings_fonts(settings: Option<PathBuf>) {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var_os("DESIGNCRAFT_NO_PREFS").is_none() {
        designcraft_fonts::FontDb::global().set_app_fonts_dir(settings.map(|dir| dir.join("Fonts")));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = settings;
}

/// DesignCraft's own fonts folder ([`use_settings_fonts`]), whether or not it exists yet; `None`
/// when there is none (the browser, an isolated run, no settings folder).
pub fn app_fonts_folder() -> Option<PathBuf> {
    designcraft_fonts::FontDb::global().app_fonts_dir()
}

/// The folder that holds settings and recovery data instead of the user's profile, as
/// [`root_with`] finds it for this process.
pub fn root() -> Option<OsString> {
    root_with(|key| std::env::var_os(key), executable_dir().as_deref())
}

/// Whether this is a portable install whose data folder is in use: its settings stay beside it,
/// apart from the user's profile. Not while `DESIGNCRAFT_CONFIG_DIR` is set: that folder is used instead.
pub fn is_portable() -> bool {
    is_portable_with(|key| std::env::var_os(key), executable_dir().as_deref())
}

fn is_portable_with(env: impl Fn(&str) -> Option<OsString>, exe_dir: Option<&Path>) -> bool {
    env("DESIGNCRAFT_CONFIG_DIR").is_none() && exe_dir.and_then(portable_dir).is_some()
}

/// The data folder of a portable install that could not be used because it is not writable, for
/// the start-up warning. None when `DESIGNCRAFT_CONFIG_DIR` is set: the portable folder is not
/// wanted then.
pub fn unwritable_portable_dir() -> Option<PathBuf> {
    unwritable_portable_dir_with(|key| std::env::var_os(key), executable_dir().as_deref())
}

/// Whether `dir` exists, or can be created, and takes a new file.
fn ensure_writable(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let result = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).map(drop);
    let _ = std::fs::remove_file(&probe);
    result
}

fn config_dir_with(os: &str, env: impl Fn(&str) -> Option<OsString>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(root) = root_with(&env, exe_dir) {
        // An explicitly empty override must not fall back to the user's profile.
        return (!root.is_empty()).then(|| PathBuf::from(root));
    }
    match os {
        "macos" => env("HOME").map(|p| PathBuf::from(p).join("Library/Application Support/DesignCraft")),
        "windows" => env("APPDATA").map(|p| PathBuf::from(p).join("DesignCraft")),
        _ => {
            env("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| env("HOME").map(|p| PathBuf::from(p).join(".config"))).map(|p| p.join("designcraft"))
        }
    }
}

/// The folder that holds settings and recovery data instead of the user's profile:
/// `DESIGNCRAFT_CONFIG_DIR` (empty: none at all), else a portable install's data folder.
pub fn root_with(env: impl Fn(&str) -> Option<OsString>, exe_dir: Option<&Path>) -> Option<OsString> {
    env("DESIGNCRAFT_CONFIG_DIR").or_else(|| exe_dir.and_then(portable_dir).map(PathBuf::into_os_string))
}

/// `<dir>/DesignCraftData` when `dir` holds [`PORTABLE_MARKER`], where `dir` is the folder the
/// user sees the app in: the executable's, or the one holding `DesignCraft.app` when the executable
/// sits inside a macOS bundle (`DesignCraft.app/Contents/MacOS`, signed, never edited by hand).
/// A folder named like the marker is no marker. A data folder that cannot be written (a portable
/// copy unzipped into Program Files) is no portable install either: settings and recovery would be
/// lost without a word, so the platform paths are used and [`unwritable_portable_dir`] says why.
fn portable_dir(exe_dir: &Path) -> Option<PathBuf> {
    marked_data_dir(exe_dir).filter(|data| writable(data))
}

fn marked_data_dir(exe_dir: &Path) -> Option<PathBuf> {
    let dir = app_bundle_parent(exe_dir).unwrap_or(exe_dir);
    dir.join(PORTABLE_MARKER).is_file().then(|| dir.join(PORTABLE_DATA_DIR))
}

/// Whether `dir` exists, or can be created, and takes a new file: read-only attributes and
/// permissions are only known by trying.
fn writable(dir: &Path) -> bool {
    ensure_writable(dir).is_ok()
}

/// The folder holding `X.app` when `exe_dir` is `X.app/Contents/MacOS`.
fn app_bundle_parent(exe_dir: &Path) -> Option<&Path> {
    let contents = exe_dir.parent().filter(|_| exe_dir.file_name() == Some("MacOS".as_ref()))?;
    let bundle = contents.parent().filter(|_| contents.file_name() == Some("Contents".as_ref()))?;
    bundle.extension().filter(|ext| *ext == "app").and(bundle.parent())
}

fn unwritable_portable_dir_with(env: impl Fn(&str) -> Option<OsString>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if env("DESIGNCRAFT_CONFIG_DIR").is_some() {
        return None;
    }
    exe_dir.and_then(marked_data_dir).filter(|data| !writable(data))
}

/// The folder of this process's executable: the desktop app and `designcraft-cli` sit side by
/// side, so a portable marker beside one is beside the other.
fn executable_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(key: &str) -> Option<OsString> {
        match key {
            "HOME" => Some("/user".into()),
            "APPDATA" => Some("/roaming".into()),
            "XDG_CONFIG_HOME" => Some("/xdg-config".into()),
            _ => None,
        }
    }

    #[test]
    fn isolated_profile_overrides_every_platform() {
        for os in ["macos", "windows", "linux"] {
            let dir = config_dir_with(os, |key| if key == "DESIGNCRAFT_CONFIG_DIR" { Some("/isolated".into()) } else { environment(key) }, None);
            assert_eq!(dir, Some(PathBuf::from("/isolated")));
        }
    }

    #[test]
    fn empty_override_never_reads_or_writes_the_default_profile() {
        assert_eq!(
            config_dir_with("macos", |key| { if key == "DESIGNCRAFT_CONFIG_DIR" { Some(OsString::new()) } else { environment(key) } }, None),
            None
        );
    }

    /// A folder standing in for the executable's; `marker` puts `portable.txt` in it, or not.
    fn install(name: &str, marker: impl FnOnce(&Path)) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("designcraft-profile-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        marker(&dir.join(PORTABLE_MARKER));
        dir
    }

    #[test]
    fn portable_marker_keeps_settings_next_to_the_executable() {
        let exe = install("portable", |marker| std::fs::write(marker, "").unwrap());
        for os in ["macos", "windows", "linux"] {
            assert_eq!(config_dir_with(os, environment, Some(&exe)), Some(exe.join("DesignCraftData")));
        }
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn inside_a_macos_bundle_the_marker_sits_next_to_the_app() {
        let folder = install("bundle", |marker| std::fs::write(marker, "").unwrap());
        let exe = folder.join("DesignCraft.app/Contents/MacOS");
        std::fs::create_dir_all(&exe).unwrap();
        assert_eq!(config_dir_with("macos", environment, Some(&exe)), Some(folder.join("DesignCraftData")));
        // a marker dropped inside the bundle is not looked at
        std::fs::remove_file(folder.join(PORTABLE_MARKER)).unwrap();
        std::fs::write(exe.join(PORTABLE_MARKER), "").unwrap();
        assert_eq!(config_dir_with("macos", environment, Some(&exe)), Some("/user/Library/Application Support/DesignCraft".into()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn without_a_marker_file_the_platform_paths_stay() {
        let plain = install("plain", |_| {});
        let folder = install("marker-folder", |marker| std::fs::create_dir(marker).unwrap());
        for exe in [&plain, &folder] {
            assert_eq!(config_dir_with("windows", environment, Some(exe)), Some("/roaming/DesignCraft".into()));
            assert_eq!(root_with(environment, Some(exe)), None);
        }
        let _ = std::fs::remove_dir_all(&plain);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Unix only: permissions are how a test makes a folder read-only. Root writes through them,
    /// so under root there is nothing to show and the test returns.
    #[cfg(unix)]
    #[test]
    fn a_portable_install_that_cannot_write_its_data_uses_the_platform_paths() {
        use std::os::unix::fs::PermissionsExt;
        let set_mode = |dir: &Path, mode| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
        // DesignCraftData cannot be created
        let exe = install("read-only", |marker| std::fs::write(marker, "").unwrap());
        set_mode(&exe, 0o555);
        if std::fs::write(exe.join("root"), "").is_ok() {
            eprintln!("running as root: read-only folders are writable, nothing to test");
            set_mode(&exe, 0o755);
            let _ = std::fs::remove_dir_all(&exe);
            return;
        }
        assert_eq!(config_dir_with("windows", environment, Some(&exe)), Some("/roaming/DesignCraft".into()));
        assert_eq!(root_with(environment, Some(&exe)), None);
        assert_eq!(unwritable_portable_dir_with(environment, Some(&exe)), Some(exe.join("DesignCraftData")));
        set_mode(&exe, 0o755);
        // DesignCraftData is there, but nothing can be written in it
        let data = exe.join(PORTABLE_DATA_DIR);
        std::fs::create_dir(&data).unwrap();
        set_mode(&data, 0o555);
        assert_eq!(config_dir_with("windows", environment, Some(&exe)), Some("/roaming/DesignCraft".into()));
        assert_eq!(unwritable_portable_dir_with(environment, Some(&exe)), Some(data.clone()));
        // the override still wins, so there is nothing to warn about
        assert_eq!(
            unwritable_portable_dir_with(|key| if key == "DESIGNCRAFT_CONFIG_DIR" { Some("/isolated".into()) } else { None }, Some(&exe)),
            None
        );
        set_mode(&data, 0o755);
        assert_eq!(config_dir_with("windows", environment, Some(&exe)), Some(data));
        assert_eq!(unwritable_portable_dir_with(environment, Some(&exe)), None);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn isolated_profile_wins_over_a_portable_install() {
        let exe = install("override", |marker| std::fs::write(marker, "").unwrap());
        let isolated = |key: &str| if key == "DESIGNCRAFT_CONFIG_DIR" { Some("/isolated".into()) } else { environment(key) };
        assert_eq!(config_dir_with("windows", isolated, Some(&exe)), Some("/isolated".into()));
        let empty = |key: &str| if key == "DESIGNCRAFT_CONFIG_DIR" { Some(OsString::new()) } else { environment(key) };
        assert_eq!(config_dir_with("windows", empty, Some(&exe)), None);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn unset_override_preserves_existing_platform_paths() {
        assert_eq!(config_dir_with("macos", environment, None), Some("/user/Library/Application Support/DesignCraft".into()));
        assert_eq!(config_dir_with("windows", environment, None), Some("/roaming/DesignCraft".into()));
        assert_eq!(config_dir_with("linux", environment, None), Some("/xdg-config/designcraft".into()));
        assert_eq!(
            config_dir_with("linux", |key| if key == "HOME" { environment(key) } else { None }, None),
            Some("/user/.config/designcraft".into())
        );
    }
}
