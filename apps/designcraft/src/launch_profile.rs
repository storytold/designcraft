//! DesignCraft's `craft-nightly` isolation specification.
//!
//! Nightly builds self-isolate into `craft_nightly::canonical_profile_root("designcraft")` on
//! direct launch and also accept ArtCraft Launcher's `--launch-profile nightly-v1 --profile-root`
//! arguments, fenced away from stable settings, installs, and portable layouts.

use std::ffi::OsString;
use std::path::{Component, PathBuf};

use craft_nightly::AppProfileSpec;

const FOLDER_ONLY_ENTRIES: &[&str] = &["Recovery", "logs"];

/// Builds DesignCraft's [`AppProfileSpec`] for `craft-nightly` startup parsing and fencing.
pub fn spec() -> AppProfileSpec {
    AppProfileSpec {
        app_id: "designcraft",
        display_name: "DesignCraft",
        stable_dir_names: &["DesignCraft", "designcraft"],
        stable_package_id: designcraft_ui_egui::channel::APP_ID,
        nightly_package_id: designcraft_ui_egui::channel::NIGHTLY_PACKAGE_ID,
        profile_root_env: None,
        forbidden_env_vars: &["DESIGNCRAFT_CONFIG_DIR"],
        portable_markers: &[crate::profile::PORTABLE_MARKER],
        folder_only_entries: FOLDER_ONLY_ENTRIES,
        extra_forbidden_roots: extra_forbidden_roots_with(|key| std::env::var_os(key)),
    }
}

fn abs_env(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    let value = env(key).filter(|v| !v.is_empty())?;
    let path = PathBuf::from(value);
    (path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir))).then_some(path)
}

fn extra_forbidden_roots_with(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut roots = Vec::new();
        if let Some(local) = abs_env(&env, "LOCALAPPDATA") {
            roots.push(local.join("Programs").join("ArtCraft").join("DesignCraft"));
        }
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = abs_env(&env, key) {
                roots.push(base.join("ArtCraft").join("DesignCraft"));
            }
        }
        roots
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut roots = vec![PathBuf::from("/usr/bin/designcraft"), PathBuf::from("/usr/local/bin/designcraft"), PathBuf::from("/opt/designcraft")];
        if let Some(home) = abs_env(&env, "HOME") {
            roots.push(home.join(".var/app/ai.storyteller.designcraft"));
        }
        roots
    }

    #[cfg(target_os = "macos")]
    {
        let mut roots = vec![PathBuf::from("/Applications/DesignCraft.app")];
        if let Some(home) = abs_env(&env, "HOME") {
            let library = home.join("Library");
            roots.push(library.join("Preferences/DesignCraft.plist"));
            roots.push(library.join("Preferences/ai.storyteller.designcraft.plist"));
            roots.push(library.join("Saved Application State/ai.storyteller.designcraft.savedState"));
            roots.push(home.join("Applications/DesignCraft.app"));
        }
        roots
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = env;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use craft_nightly::{
        BuildFlavor, NIGHTLY_V1_CONTRACT, Profile, ProfileError, StartupOptions, canonical_profile_root, launch_arguments, parse_startup,
        validate_and_prepare_root, version_query_arguments,
    };

    use super::{FOLDER_ONLY_ENTRIES, spec};

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn absolute() -> &'static str {
        if cfg!(windows) { r"C:\NightlyData\profiles\designcraft" } else { "/nightly-data/profiles/designcraft" }
    }

    #[test]
    fn spec_preserves_designcraft_isolation_boundaries() {
        let s = spec();
        assert_eq!(s.app_id, "designcraft");
        assert_eq!(s.display_name, "DesignCraft");
        assert_eq!(s.stable_dir_names, &["DesignCraft", "designcraft"]);
        assert_eq!(s.stable_package_id, designcraft_ui_egui::channel::APP_ID);
        assert_eq!(s.nightly_package_id, designcraft_ui_egui::channel::NIGHTLY_PACKAGE_ID);
        assert_eq!(s.profile_root_env, None);
        assert_eq!(s.forbidden_env_vars, &["DESIGNCRAFT_CONFIG_DIR"]);
        assert_eq!(s.portable_markers, &[crate::profile::PORTABLE_MARKER]);
        assert_eq!(s.folder_only_entries, FOLDER_ONLY_ENTRIES);
    }

    #[test]
    fn direct_nightly_launch_self_isolates_into_canonical_profile_root() {
        let s = spec();
        let expected_root = canonical_profile_root("designcraft").unwrap();
        let user_args = args(&["brochure.designcraft", "poster.idml"]);
        let launch = parse_startup(BuildFlavor::NightlyV1, &s, user_args.clone(), &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(expected_root));
        assert_eq!(launch.passthrough_args, user_args);
        assert!(launch.leading_flags.is_empty());
    }

    #[test]
    fn explicit_launcher_arguments_are_parsed_without_reinterpreting_file_names() {
        let s = spec();
        let root = Path::new(absolute());
        let user_args = args(&["--profile-root", "design with spaces.designcraft"]);
        let argv = launch_arguments(root, &user_args);
        let launch = parse_startup(BuildFlavor::NightlyV1, &s, argv, &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(root.to_path_buf()));
        assert_eq!(launch.passthrough_args, user_args);
    }

    #[test]
    fn stable_build_keeps_normal_args_and_refuses_nightly_flags() {
        let s = spec();
        for argv in [args(&[]), args(&["--sample", "a.idml"]), args(&["--", "--launch-profile", "file.designcraft"])] {
            let launch = parse_startup(BuildFlavor::Stable, &s, argv.clone(), &StartupOptions::new()).unwrap();
            assert_eq!(launch.profile, Profile::Stable);
            assert_eq!(launch.passthrough_args, argv);
        }
        let nightly_argv = launch_arguments(Path::new(absolute()), &[]);
        let err = parse_startup(BuildFlavor::Stable, &s, nightly_argv, &StartupOptions::new()).unwrap_err();
        assert!(matches!(err, ProfileError::NightlyFlagsInStableBuild));
    }

    #[test]
    fn version_queries_are_recognized_for_plain_and_launcher_invocations() {
        let s = spec();
        let root = Path::new(absolute());
        for flag in ["--version", "-V"] {
            let plain = parse_startup(BuildFlavor::NightlyV1, &s, args(&[flag]), &StartupOptions::new()).unwrap();
            assert!(plain.is_version_query(), "plain {flag}");

            let after_separator = parse_startup(BuildFlavor::NightlyV1, &s, launch_arguments(root, &args(&[flag])), &StartupOptions::new()).unwrap();
            assert!(!after_separator.is_version_query(), "launcher {flag} after `--` is a file name");

            let without_sep = parse_startup(
                BuildFlavor::NightlyV1,
                &s,
                args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), flag]),
                &StartupOptions::new(),
            )
            .unwrap();
            assert!(without_sep.is_version_query(), "launcher without separator {flag}");
        }
        let via_launcher = parse_startup(BuildFlavor::NightlyV1, &s, version_query_arguments(root), &StartupOptions::new()).unwrap();
        assert!(via_launcher.is_version_query(), "launcher version query");
        let file_named_version = parse_startup(BuildFlavor::NightlyV1, &s, args(&["--", "--version"]), &StartupOptions::new()).unwrap();
        assert!(!file_named_version.is_version_query());
    }

    #[test]
    fn nightly_profile_reopens_after_saving_settings_and_session_state() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!("designcraft-nightly-reopen-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        let s = spec();

        let confirmed = validate_and_prepare_root(&root, &s).unwrap();
        assert_eq!(confirmed, root);
        for name in ["ui.json", "prefs.json", "nightly-session.lock", "nightly-session.json"] {
            std::fs::write(confirmed.join(name), b"saved profile data").unwrap();
        }
        for name in FOLDER_ONLY_ENTRIES {
            std::fs::create_dir(confirmed.join(name)).unwrap();
        }
        assert_eq!(validate_and_prepare_root(&root, &s).unwrap(), confirmed);
        for name in ["ui.json", "prefs.json", "nightly-session.lock", "nightly-session.json"] {
            assert_eq!(std::fs::read(confirmed.join(name)).unwrap(), b"saved profile data", "{name} changed when reopening");
        }

        for name in FOLDER_ONLY_ENTRIES {
            let path = confirmed.join(name);
            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, b"not a directory").unwrap();
            assert!(validate_and_prepare_root(&root, &s).is_err(), "{name} must stay a directory");
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
        }

        let invalid = confirmed.join("ordinary-file");
        std::fs::write(&invalid, b"existing file").unwrap();
        let argv = launch_arguments(&invalid, &[]);
        assert!(craft_nightly::current().is_none());
        let result = craft_nightly::prepare_launch(BuildFlavor::NightlyV1, &s, argv, &StartupOptions::new());
        assert!(matches!(result, Err(ProfileError::NotADirectory(_))));
        assert!(craft_nightly::current().is_none());
        assert_eq!(std::fs::read(invalid).unwrap(), b"existing file");

        let _ = std::fs::remove_dir_all(&root);
    }
}
