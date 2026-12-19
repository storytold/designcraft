//! Plain `designcraft-cli mcp` in the open window: the agents channel is signed in with the
//! window's token through the challenge handshake (a listener without the token gets nothing), the
//! live backend goes to the window the connection file names and to a headless session otherwise,
//! and a headless session made with the app's agent folders stays inside them.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use craft_automation::security::{self, AuthStep, ServerHandshake};
use craft_control::agents::{AgentSettings, CONNECTION_FILE, Connection, TOKEN_FILE, WhenAppClosed, write_connection};
use designcraft_mcp::agents::{self, LiveConfig};
use designcraft_mcp::{Backend, Headless, Remote, Server};
use serde_json::{Value, json};

/// A fresh, empty folder for one test.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dc-mcp-agents-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A window stand-in on a loopback port: it authenticates each connection with `token` as the
/// app's agents channel does, answers `document.inspect` and `agent.folders`, and reports every
/// control method it was sent after authenticating.
fn fake_window(token: String, folders: Value) -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let (token, folders, tx) = (token.clone(), folders.clone(), tx.clone());
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                let mut handshake = ServerHandshake::new();
                let mut authenticated = false;
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { return };
                    if !authenticated {
                        let (reply, step) = handshake.reply(&line, &token);
                        authenticated = step == AuthStep::Authenticated;
                        if writeln!(out, "{reply}").is_err() || step == AuthStep::Rejected {
                            return;
                        }
                        continue;
                    }
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let method = req["method"].as_str().unwrap_or("").to_string();
                    let result = match method.as_str() {
                        "agent.folders" => folders.clone(),
                        _ => json!({"window": true}),
                    };
                    let _ = tx.send(method);
                    if writeln!(out, "{}", json!({"id": req["id"], "ok": true, "result": result})).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, rx)
}

#[test]
fn the_agents_channel_signs_in_only_with_the_windows_token() {
    let token = security::generate_token().unwrap();
    let (port, seen) = fake_window(token.clone(), json!({}));
    let mut remote = Remote::agents(port, token).unwrap();
    assert_eq!(remote.call("document.inspect", json!({})).unwrap()["window"], true);
    assert_eq!(seen.recv().unwrap(), "document.inspect");

    // A listener that holds another token can't prove it holds this one: nothing is sent to it.
    let other = security::generate_token().unwrap();
    let (port, seen) = fake_window(other, json!({}));
    let refused = Remote::agents(port, security::generate_token().unwrap()).err().expect("a stranger's listener was trusted");
    assert!(refused.to_string().contains("could not prove"), "{refused}");
    assert!(seen.try_recv().is_err(), "a method reached a listener without the token");
}

#[test]
fn a_file_kept_for_the_window_stays_in_its_agent_folders() {
    let base = folder("keep");
    let (inside, outside) = (base.join("agents"), base.join("elsewhere"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let token = security::generate_token().unwrap();
    let answer = json!({"read_folder": inside, "write_folder": inside});
    let (port, _) = fake_window(token.clone(), answer);
    let mut remote = Remote::agents(port, token).unwrap();
    remote.write_file(inside.join("page.png").to_str().unwrap(), b"png").unwrap();
    let refused = remote.write_file(outside.join("page.png").to_str().unwrap(), b"png").unwrap_err();
    assert!(refused.contains("outside the write root"), "{refused}");
    assert!(inside.join("page.png").exists() && !outside.join("page.png").exists());
    let _ = std::fs::remove_dir_all(base);
}

fn yes(_: &Path) -> bool {
    true
}

fn no(_: &Path) -> bool {
    false
}

/// The live backend for the settings folder `dir`, with the switch `allowed`.
fn live(dir: &Path, allowed: fn(&Path) -> bool, default: Option<PathBuf>) -> Server {
    let mut cfg = LiveConfig::new(dir.to_path_buf(), Box::new(|| Ok(Headless::with_document())));
    cfg.allowed = allowed;
    cfg.default_folder = default;
    Server::new(Box::new(agents::live(cfg)))
}

fn tool(server: &mut Server, name: &str, arguments: Value) -> (bool, String) {
    let reply = server.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}})).unwrap();
    (reply["result"]["isError"] == true, reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string())
}

#[test]
fn plain_mcp_works_in_the_window_the_connection_file_names() {
    let dir = folder("window");
    let token = security::generate_token().unwrap();
    std::fs::write(dir.join(TOKEN_FILE), &token).unwrap();
    // On Unix a token others could read is refused, as the window's own token file is owner-only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(TOKEN_FILE), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (port, seen) = fake_window(token, json!({"read_folder": "R", "write_folder": "W"}));
    write_connection(&dir, &Connection::new(port, dir.join(TOKEN_FILE), "DesignCraft test")).unwrap();
    let mut server = live(&dir, yes, None);
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(!failed, "{text}");
    assert_eq!(seen.recv().unwrap(), "document.inspect");
    let (_, folders) = tool(&mut server, "agent_folders", json!({}));
    assert!(folders.contains("\"W\""), "the window answers agent_folders: {folders}");
    let _ = std::fs::remove_dir_all(dir);
}

/// With automation roots, the window is used only while its agent folders lie inside them; a window
/// whose folders reach past them gets nothing, and the session works headless inside the roots.
#[test]
fn mcp_with_roots_uses_the_window_only_inside_them() {
    let base = folder("roots-window");
    let (settings_dir, work) = (base.join("settings"), base.join("work"));
    let (agents_folder, elsewhere) = (work.join("agents"), base.join("elsewhere"));
    for dir in [&settings_dir, &agents_folder, &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let token = security::generate_token().unwrap();
    std::fs::write(settings_dir.join(TOKEN_FILE), &token).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(settings_dir.join(TOKEN_FILE), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (port, seen) = fake_window(token, json!({}));
    write_connection(&settings_dir, &Connection::new(port, settings_dir.join(TOKEN_FILE), "DesignCraft test")).unwrap();
    let server_with = |folder: &Path| {
        let mut settings = AgentSettings::default();
        settings.read_root = folder.to_string_lossy().into_owned();
        settings.write_root = settings.read_root.clone();
        agents::write_settings(&settings_dir, &settings, true).unwrap();
        let mut cfg = LiveConfig::new(settings_dir.clone(), Box::new(|| Ok(Headless::with_document())));
        cfg.allowed = yes;
        cfg.default_folder = None;
        cfg.roots = designcraft_engine::file_access::AutomationRoots::new(&[work.as_path()], &[work.as_path()]).unwrap();
        Server::new(Box::new(agents::live(cfg)))
    };

    let mut server = server_with(&agents_folder);
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(!failed, "{text}");
    assert_eq!(seen.recv().unwrap(), "document.inspect", "the window inside the roots wasn't used");

    let mut server = server_with(&elsewhere);
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(!failed, "{text}");
    let (_, folders) = tool(&mut server, "agent_folders", json!({}));
    assert!(folders.contains("work") && !folders.contains("elsewhere"), "not headless inside the roots: {folders}");
    assert!(seen.try_recv().is_err(), "a call reached a window whose folders lie outside the roots");
    let _ = std::fs::remove_dir_all(base);
}

/// The switch off: with the command's roots, a session without a window kept inside them, whose
/// window tools say there is no window; without them, nothing to keep a session to, so no call is
/// served (rule 18) -- never an unconfined session.
#[test]
fn without_a_window_plain_mcp_works_headless_only_inside_roots() {
    let dir = folder("off");
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut server = live(&dir, no, None);
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(failed && text.contains("may not use"), "served without the switch or roots: {text}");
    let (_, folders) = tool(&mut server, "agent_folders", json!({}));
    assert!(!folders.contains("unrestricted"), "{folders}");

    let mut cfg = LiveConfig::new(dir.clone(), Box::new(|| Ok(Headless::with_document())));
    cfg.allowed = no;
    cfg.roots = designcraft_engine::file_access::AutomationRoots::new(&[work.as_path()], &[work.as_path()]).unwrap();
    let mut server = Server::new(Box::new(agents::live(cfg)));
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(!failed, "{text}");
    let (_, folders) = tool(&mut server, "agent_folders", json!({}));
    assert!(folders.contains("work") && !folders.contains("unrestricted"), "{folders}");
    let (failed, text) = tool(&mut server, "menu_list", json!({}));
    assert!(failed && text.contains("no DesignCraft window"), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_closed_app_set_to_headless_keeps_agents_in_its_agent_folder() {
    let dir = folder("closed");
    let (settings_dir, agent_folder, outside) = (dir.join("settings"), dir.join("Agents"), dir.join("elsewhere"));
    std::fs::create_dir_all(&outside).unwrap();
    let mut settings = AgentSettings::default();
    settings.when_app_closed = WhenAppClosed::Headless;
    agents::write_settings(&settings_dir, &settings, false).unwrap();
    let mut server = live(&settings_dir, yes, Some(agent_folder.clone()));
    let (_, folders) = tool(&mut server, "agent_folders", json!({}));
    assert!(folders.contains("Agents") && !folders.contains("unrestricted"), "{folders}");
    tool(&mut server, "new_document", json!({}));
    let (failed, text) = tool(&mut server, "save_document", json!({"path": outside.join("a.designcraft")}));
    assert!(failed && text.contains("outside the write root"), "{text}");
    let (failed, text) = tool(&mut server, "save_document", json!({"path": agent_folder.join("a.designcraft")}));
    assert!(!failed, "{text}");
    assert!(agent_folder.join("a.designcraft").exists() && !outside.join("a.designcraft").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_agent_folder_reaches_the_agent_settings() {
    // The person made their home folder (here `base`) the write folder: the settings folder inside
    // it, which holds the agent settings and token, still takes no agent write, made yet or not.
    let base = folder("guard");
    let settings = base.join("settings");
    let mut folders = craft_control::agents::AgentFolders::default();
    folders.write = Some(base.clone());
    let roots = agents::roots_for(&folders, Some(&settings)).unwrap();
    let write = designcraft_engine::file_access::Access::Write;
    let refused = roots.check(settings.join("agents.json"), write).unwrap_err();
    assert!(refused.contains("settings folder"), "{refused}");
    assert!(roots.check(base.join("page.png"), write).is_ok());
    std::fs::create_dir_all(&settings).unwrap();
    assert!(roots.check(settings.join(TOKEN_FILE), write).is_err());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_settings_folder_that_cant_be_resolved_gives_no_roots() {
    // Fail closed: roots that might not keep agents out of the settings folder are not handed out.
    let base = folder("unresolved");
    #[cfg(windows)]
    let settings = base.join("NUL");
    #[cfg(unix)]
    let settings = {
        let link = base.join("settings");
        std::os::unix::fs::symlink(base.join("nowhere"), &link).unwrap();
        link
    };
    let mut folders = craft_control::agents::AgentFolders::default();
    folders.write = Some(base.clone());
    assert!(agents::roots_for(&folders, Some(&settings)).is_err());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_file_kept_for_the_window_also_stays_in_the_commands_write_root() {
    // The window's folders narrow what `designcraft-cli mcp --automation-write-root` allows; they
    // don't widen it.
    let base = folder("command-roots");
    let (window, command) = (base.join("window"), base.join("window").join("command"));
    std::fs::create_dir_all(&command).unwrap();
    let token = security::generate_token().unwrap();
    let (port, _) = fake_window(token.clone(), json!({"read_folder": window, "write_folder": window}));
    let mut remote = Remote::agents(port, token).unwrap();
    let roots = designcraft_engine::file_access::AutomationRoots::new(&[command.as_path()], &[command.as_path()]).unwrap();
    designcraft_engine::file_access::confine(roots.as_ref(), || {
        assert!(remote.write_file(command.join("in.png").to_str().unwrap(), b"png").is_ok());
        assert!(remote.write_file(window.join("out.png").to_str().unwrap(), b"png").is_err(), "the command's write root was ignored");
    });
    assert!(!window.join("out.png").exists());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_closed_app_set_to_error_says_so() {
    let dir = folder("error");
    let mut settings = AgentSettings::default();
    settings.when_app_closed = WhenAppClosed::Error;
    agents::write_settings(&dir, &settings, false).unwrap();
    let mut server = live(&dir, yes, None);
    let (failed, text) = tool(&mut server, "inspect_document", json!({}));
    assert!(failed && text.contains("isn't running"), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Only a saved `connectAgents: true` lets agents into the window: a Control Port saved before the
/// setting existed (or with it missing) is configuration, not consent.
#[test]
fn a_saved_control_port_is_not_consent() {
    let dir = folder("consent");
    std::fs::write(dir.join(agents::SETTINGS_FILE), json!({"controlPort": 7979}).to_string()).unwrap();
    assert!(!agents::read_consent(&dir), "a saved Control Port let agents in");
    let mut settings = AgentSettings::default();
    settings.control_port = 7979;
    agents::write_settings(&dir, &settings, true).unwrap();
    assert!(agents::read_consent(&dir), "the person's consent was not read back");
    agents::write_settings(&dir, &settings, false).unwrap();
    assert!(!agents::read_consent(&dir));
    let _ = std::fs::remove_dir_all(dir);
}

/// `mcp --connect PORT` works in the window that takes agents on PORT, inside the folders it keeps
/// them to, with no roots of its own; with roots, only while those folders lie inside them. It
/// refuses the window on another port and an app that keeps agents inside no folders.
#[test]
fn connect_works_in_the_windows_agent_folders_only() {
    let base = folder("connect");
    let (settings_dir, work, elsewhere) = (base.join("settings"), base.join("work"), base.join("elsewhere"));
    for dir in [&settings_dir, &work, &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let token = security::generate_token().unwrap();
    std::fs::write(settings_dir.join(TOKEN_FILE), &token).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(settings_dir.join(TOKEN_FILE), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut settings = AgentSettings::default();
    settings.read_root = work.to_string_lossy().into_owned();
    settings.write_root = settings.read_root.clone();
    agents::write_settings(&settings_dir, &settings, true).unwrap();
    let publish = |answer: Value| {
        let (port, seen) = fake_window(token.clone(), answer);
        write_connection(&settings_dir, &Connection::new(port, settings_dir.join(TOKEN_FILE), "DesignCraft test")).unwrap();
        (port, seen)
    };

    let (port, seen) = publish(json!({"read_folder": work, "write_folder": work}));
    let mut remote = agents::connect_window(&settings_dir, port, None, None).unwrap();
    assert_eq!(seen.recv().unwrap(), "agent.folders");
    remote.call("document.inspect", json!({})).unwrap();
    assert_eq!(seen.recv().unwrap(), "document.inspect", "the window's agents channel wasn't used");

    let roots = |dir: &Path| designcraft_engine::file_access::AutomationRoots::new(&[dir], &[dir]).unwrap().unwrap();
    assert!(agents::connect_window(&settings_dir, port, Some(&*roots(&base)), None).is_ok());
    let outside = agents::connect_window(&settings_dir, port, Some(&*roots(&elsewhere)), None).err().expect("used a window outside the roots");
    assert!(outside.contains("isn't inside the automation roots"), "{outside}");

    let wrong = agents::connect_window(&settings_dir, port.wrapping_add(1), None, None).err().expect("used a port the window doesn't take agents on");
    assert!(wrong.contains("--control"), "{wrong}");

    let (port, _) = publish(json!({"read_folder": null, "write_folder": null, "unrestricted": true}));
    let unconfined = agents::connect_window(&settings_dir, port, None, None).err().expect("served an app that keeps agents inside no folders");
    assert!(unconfined.contains("inside no folders"), "{unconfined}");

    std::fs::remove_file(settings_dir.join(CONNECTION_FILE)).unwrap();
    let none = agents::connect_window(&settings_dir, port, None, None).err().expect("served with no window taking agents");
    assert!(none.contains("no DesignCraft window takes agents"), "{none}");
    let _ = std::fs::remove_dir_all(base);
}
