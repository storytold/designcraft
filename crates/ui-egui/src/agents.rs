//! Agents in the open window: Preferences › AI Agents › Let AI agents use this window lets agents
//! into this window; with the suite's `AI-MCP` flag, the ArtCraft Launcher's switch decides instead.
//!
//! The switch, the control server, its token and the connection file `designcraft-cli mcp` finds
//! the window by are the framework's (`craft_automation::agents::AgentSwitch` and `AgentLink`).
//! DesignCraft supplies its agent settings (saved by the desktop app, `app.agentSettings`), runs
//! the requests that arrive through its own control methods ([`crate::control::handle`]), and
//! keeps them inside the agent folders: the folders set on the Agents page of Preferences, or
//! `Documents/ArtCraft/Agents/DesignCraft` for an empty one ([`AgentScope`], made by the desktop
//! app with the same folder checks a headless agent session runs under).

use std::path::PathBuf;
use std::sync::Arc;

use craft_automation::agents::{AgentLink, AgentLinkStatus, AgentSettings, AgentSwitch, LinkProblem};
use craft_automation::control::ControlChannel;
use craft_control::agents::AgentFolders;
use craft_ui::runtime::windows::WindowHost;
use serde_json::{Value, json};

use crate::control::{AgentScope, ControlRequest};

/// The UI command the Agents page runs to change the agent settings.
pub const SETTINGS_COMMAND: &str = "app.agentSettings";

impl crate::DesignApp {
    /// Whether what runs now came from the `--control` channel: one of its requests, or a click or
    /// key it queued that this frame applies. Such input may not change who may use the window.
    pub(crate) fn control_input(&self) -> bool {
        self.in_control || self.control_input_frame.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Saves the agent settings and DesignCraft's own consent (Let AI agents use this window, without
/// the `AI-MCP` flag) where `designcraft-cli mcp` reads them; `Err` says why it couldn't.
pub type SaveFn = Box<dyn Fn(&AgentSettings, bool) -> Result<(), String>>;
/// The scope agent requests run in for these folders; `Err` when they can't be used.
pub type ScopeFn = Box<dyn Fn(&AgentFolders) -> Result<AgentScope, String>>;

/// The agents link of the open window.
pub struct Agents {
    /// The link; `None` while the launch options (`--control`) manage the control channel.
    link: Option<AgentLink>,
    /// The status shown while the launch options manage the control channel.
    launch: AgentLinkStatus,
    switch: AgentSwitch,
    settings: AgentSettings,
    /// DesignCraft's own consent: without the flag, Let AI agents use this window lets agents in.
    consent: bool,
    save: SaveFn,
    scope_for: ScopeFn,
    channel: Option<ControlChannel>,
    /// What agent requests may do now; `None` until the link runs.
    scope: Option<Arc<AgentScope>>,
    default_folder: Option<PathBuf>,
}

impl Agents {
    /// The link for the window, keeping its token and connection file in `settings_dir`, naming
    /// `app` (the version string) in the connection file, following `switch` with the saved
    /// `settings`; `save` stores the settings when the Agents page changes them, `scope_for` makes
    /// what agent requests may do with the agent folders.
    pub fn new(settings_dir: Option<PathBuf>, app: String, switch: AgentSwitch, settings: AgentSettings, save: SaveFn, scope_for: ScopeFn) -> Self {
        Self {
            link: Some(AgentLink::new(settings_dir, app)),
            launch: AgentLinkStatus::default(),
            switch,
            settings,
            consent: false,
            save,
            scope_for,
            channel: None,
            scope: None,
            default_folder: craft_control::agents::default_folder("DesignCraft"),
        }
    }

    /// The window was started with `--control port`: that channel stays as it is for the whole run
    /// and the Agents page says the launch options manage it.
    pub fn launched_with_control(mut self, port: u16) -> Self {
        self.link = None;
        self.launch.port = Some(port);
        self.launch.launch_flags = true;
        self
    }

    /// The person's saved consent (Let AI agents use this window, without the `AI-MCP` flag; off
    /// until they turn it on).
    pub fn with_consent(mut self, consent: bool) -> Self {
        self.consent = consent;
        self
    }

    /// `default` replaces the default agent folder (tests).
    pub fn with_default_folder(mut self, default: Option<PathBuf>) -> Self {
        self.default_folder = default;
        self
    }

    /// The link does its file work inside [`Self::sync`], so a test reads the result at once. Off the UI thread, as in
    /// the app, a later sync takes it in.
    #[cfg(test)]
    fn inline(mut self) -> Self {
        self.link = self.link.take().map(|link| link.jobs(Arc::new(craft_host::InlineJobs)));
        self
    }

    /// The saved agent settings.
    pub fn settings(&self) -> &AgentSettings {
        &self.settings
    }

    /// Where the link stands, for the Agents page and `ui.inspect`.
    pub fn status(&self) -> &AgentLinkStatus {
        self.link.as_ref().map_or(&self.launch, AgentLink::status)
    }

    /// The suite's `AI-MCP` flag: the launcher's switch decides, and the Agents page shows the
    /// launcher's rows; without it Preferences shows Let AI agents use this window.
    pub fn mcp_flag(&self) -> bool {
        self.switch.mcp_flag()
    }

    /// DesignCraft's own consent (Let AI agents use this window, without the flag).
    pub fn consent(&self) -> bool {
        self.consent
    }

    /// Whether agents may use DesignCraft now: with the flag the launcher's switch, without it
    /// Let AI agents use this window. Allow Agent Control off still keeps them out (the link checks it).
    pub fn allowed(&self) -> bool {
        self.switch.allows(self.consent)
    }

    /// Saves `settings` and applies them on the next [`Self::sync`].
    pub fn set(&mut self, settings: AgentSettings) -> Result<(), String> {
        (self.save)(&settings, self.consent)?;
        self.settings = settings;
        Ok(())
    }

    /// Saves the person's consent (Let AI agents use this window) and applies it on the next
    /// [`Self::sync`]. Only the person's own click on Preferences › AI Agents calls this: no command
    /// sets it, and it refuses while an agent's folders are in force and for `synthetic` input
    /// (a click or key the `--control` channel queued, [`crate::DesignApp::control_input`]), so no
    /// request, an agent's or one on the `--control` channel, can save it.
    pub fn set_consent(&mut self, consent: bool, synthetic: bool) -> Result<(), String> {
        Self::persons_own(synthetic)?;
        (self.save)(&self.settings, consent)?;
        self.consent = consent;
        Ok(())
    }

    /// Saves Allow Agent Control (off keeps agents out whatever else lets them in) and applies it on
    /// the next [`Self::sync`]. Like [`Self::set_consent`], only the person's own click sets it.
    pub fn set_allow_agent_control(&mut self, allow: bool, synthetic: bool) -> Result<(), String> {
        Self::persons_own(synthetic)?;
        let mut settings = self.settings.clone();
        settings.allow_agent_control = allow;
        (self.save)(&settings, self.consent)?;
        self.settings = settings;
        Ok(())
    }

    /// `Err` while an agent's folders are in force (its request, or a click it queued) and for
    /// `synthetic` input from the `--control` channel.
    fn persons_own(synthetic: bool) -> Result<(), String> {
        if synthetic || designcraft_engine::file_access::current().is_some() {
            return Err("only the person can choose whether agents may use DesignCraft, in Preferences › AI Agents".into());
        }
        Ok(())
    }

    /// Brings the link in line with the switch and the settings: the control server starts, moves
    /// or stops, and the agent folders are opened again when they changed.
    pub fn sync(&mut self, host: &WindowHost) {
        let allowed = self.allowed();
        let Some(link) = self.link.as_mut() else { return };
        let update = link.sync(allowed.then_some(&self.settings), host);
        if update.stopped {
            self.channel = None;
        }
        if let Some(requests) = update.requests {
            self.channel = Some(ControlChannel::new(requests));
        }
        if !update.changed {
            return;
        }
        if link.status().port.is_none() {
            self.scope = None;
            return;
        }
        let folders = self.settings.folders_with(self.default_folder.as_deref());
        let scope = (self.scope_for)(&folders).or_else(|e| {
            link.note(LinkProblem::App(format!("Agents can't open or save files: {e}")));
            (self.scope_for)(&AgentFolders::default())
        });
        // Without a scope nothing an agent sends may run: the link stops taking requests.
        self.scope = scope.ok().map(Arc::new);
        if self.scope.is_none() {
            self.channel = None;
        }
    }

    /// The next agent request to run, with what it may do. Requests whose client stopped waiting
    /// are answered and skipped.
    pub fn next_request(&mut self) -> Option<ControlRequest> {
        let scope = self.scope.clone()?;
        let request = self.channel.as_mut()?.next_request()?;
        Some(ControlRequest::for_agent(request.method, request.params, request.reply, scope))
    }

    /// `app.agentSettings`: without params, the settings, the person's consent (`connectAgents`) and
    /// where the link stands; with params, saves those settings (`controlPort`, `readRoot`,
    /// `writeRoot`, `whenAppClosed`). The consent is not among them: only the person's click sets it
    /// ([`Self::set_consent`]).
    pub fn command(&mut self, params: &Value) -> Result<Value, String> {
        let given = params.as_object().filter(|p| !p.is_empty());
        if let Some(given) = given {
            let mut next = serde_json::to_value(&self.settings).map_err(|e| e.to_string())?;
            for (key, value) in given {
                if !matches!(key.as_str(), "controlPort" | "readRoot" | "writeRoot" | "whenAppClosed") {
                    return Err(format!("`{SETTINGS_COMMAND}`: unknown setting `{key}` (controlPort, readRoot, writeRoot, whenAppClosed)"));
                }
                next[key] = value.clone();
            }
            let next: AgentSettings = serde_json::from_value(next).map_err(|e| format!("`{SETTINGS_COMMAND}`: {e}"))?;
            self.set(next)?;
        }
        Ok(json!({
            "settings": self.settings,
            "connectAgents": self.consent,
            "status": self.status(),
            "allowed": self.allowed(),
            "mcpFlag": self.mcp_flag(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_control::agents::CONNECTION_FILE;

    fn scope(_: &AgentFolders) -> Result<AgentScope, String> {
        Ok(AgentScope { roots: designcraft_engine::file_access::AutomationRoots::none(), folders: json!({}) })
    }

    fn agents(dir: &std::path::Path, switch: AgentSwitch) -> Agents {
        let mut settings = AgentSettings::default();
        settings.control_port = 0;
        Agents::new(Some(dir.to_path_buf()), "DesignCraft test".into(), switch, settings, Box::new(|_, _| Ok(())), Box::new(scope))
            .with_default_folder(Some(dir.join("Agents")))
            .inline()
    }

    #[test]
    fn the_window_serves_agents_only_while_the_launcher_switch_names_it() {
        let ctx = crate::test_window::context();
        let host = WindowHost::of(&ctx);
        let dir = tempfile::tempdir().unwrap();
        let mut off = agents(dir.path(), AgentSwitch::fixed(true, false));
        off.sync(&host);
        assert!(off.status().port.is_none() && !dir.path().join(CONNECTION_FILE).exists(), "listening with the switch off");
        assert!(off.next_request().is_none());
        let mut on = agents(dir.path(), AgentSwitch::fixed(true, true));
        on.sync(&host);
        assert!(on.status().port.is_some(), "{:?}", on.status());
        assert!(dir.path().join(CONNECTION_FILE).exists(), "the CLI finds the window through the connection file");
        drop(on);
        assert!(!dir.path().join(CONNECTION_FILE).exists(), "a closed window leaves no connection file");
    }

    #[test]
    fn allow_agent_control_lets_agents_into_the_window_without_the_flag() {
        let ctx = crate::test_window::context();
        let host = WindowHost::of(&ctx);
        let dir = tempfile::tempdir().unwrap();
        let mut off = agents(dir.path(), AgentSwitch::fixed(false, false));
        off.sync(&host);
        assert!(off.status().port.is_none(), "listening without the person's consent");
        let mut on = agents(dir.path(), AgentSwitch::fixed(false, false)).with_consent(true);
        on.sync(&host);
        assert!(on.status().port.is_some() && dir.path().join(CONNECTION_FILE).exists(), "the consent left agents out: {:?}", on.status());
        // Turning it off stops the link at once.
        on.set_consent(false, false).unwrap();
        on.sync(&host);
        assert!(on.status().port.is_none() && !dir.path().join(CONNECTION_FILE).exists(), "still listening after the consent was turned off");
        // With the flag the launcher's switch decides, whatever the app's own consent says.
        let mut flag = agents(dir.path(), AgentSwitch::fixed(true, false)).with_consent(true);
        flag.sync(&host);
        assert!(flag.status().port.is_none(), "the app's consent overrode the launcher's switch");
    }

    /// One line out, one line back.
    fn round_trip(conn: &mut (std::io::BufReader<std::net::TcpStream>, std::net::TcpStream), request: Value) -> Value {
        use std::io::{BufRead, Write};
        writeln!(conn.1, "{request}").unwrap();
        let mut line = String::new();
        conn.0.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or(Value::Null)
    }

    /// A connection to the window's agents channel, signed in through the challenge handshake
    /// with `token`; `Err` with the refusal when the window doesn't accept the proof.
    fn signed_in(port: u16, token: &str) -> Result<(std::io::BufReader<std::net::TcpStream>, std::net::TcpStream), Value> {
        use craft_automation::security::{self, ProofRole};
        let stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let mut conn = (std::io::BufReader::new(stream.try_clone().unwrap()), stream);
        let client_nonce = security::generate_nonce().unwrap();
        let challenge = round_trip(&mut conn, json!({"id": 0, "method": security::CHALLENGE_METHOD, "params": {"clientNonce": client_nonce}}));
        let server_nonce = challenge["result"]["serverNonce"].as_str().unwrap().to_string();
        let proof = security::handshake_proof(token, ProofRole::Client, &client_nonce, &server_nonce).unwrap();
        let auth = round_trip(&mut conn, json!({"id": 0, "method": security::AUTH_METHOD, "params": {"proof": proof}}));
        if auth["ok"] == true { Ok(conn) } else { Err(auth) }
    }

    #[test]
    fn an_agent_reaches_the_window_only_with_its_token_and_only_inside_its_folders() {
        use designcraft_engine::file_access::AutomationRoots;
        let ctx = crate::test_window::context();
        let dir = tempfile::tempdir().unwrap();
        let (inside, outside) = (dir.path().join("Agents"), dir.path().join("elsewhere"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let scope_for: ScopeFn = Box::new(|folders: &AgentFolders| {
            let write: Vec<&std::path::Path> = folders.write.iter().map(PathBuf::as_path).collect();
            let roots = AutomationRoots::new(&write, &write)?.unwrap_or_else(AutomationRoots::none);
            Ok(AgentScope { roots, folders: json!({"write_folder": folders.write}) })
        });
        let mut settings = AgentSettings::default();
        settings.control_port = 0;
        let agents = Agents::new(
            Some(dir.path().to_path_buf()),
            "DesignCraft test".into(),
            AgentSwitch::fixed(true, true),
            settings,
            Box::new(|_, _| Ok(())),
            scope_for,
        )
        .with_default_folder(Some(inside.clone()))
        .inline();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()).with_agents(agents);
        app.run("file.new", json!({})).unwrap();
        app.logic(&ctx);
        let connection = craft_control::agents::read_connection(dir.path()).unwrap().expect("the window publishes where agents connect");
        let token = std::fs::read_to_string(dir.path().join(craft_control::agents::TOKEN_FILE)).unwrap().trim().to_string();

        let (save_in, save_out, shot_out) =
            (inside.join("a.designcraft"), outside.join("a.designcraft"), outside.join("shot.png").to_string_lossy().into_owned());
        let (save_in_c, save_out_c) = (save_in.clone(), save_out.clone());
        let client = std::thread::spawn(move || {
            let (save_in, save_out) = (save_in_c, save_out_c);
            let port = connection.port;
            let stranger = signed_in(port, &craft_automation::security::generate_token().unwrap()).expect_err("a wrong token was accepted");
            let mut conn = signed_in(port, &token).expect("the window's own token was refused");
            let mut call = |method: &str, params: Value| round_trip(&mut conn, json!({"id": 1, "method": method, "params": params}));
            let save = |path: &PathBuf| json!({"command": "file.save", "params": {"path": path}});
            (
                stranger,
                call("engine.execute", save(&save_out)),
                call("engine.execute", save(&save_in)),
                call("ui.screenshot", json!({"path": shot_out})),
                call("agent.folders", json!({})),
                call("engine.execute", json!({"command": "app.agentSettings", "params": {"writeRoot": "/"}})),
                call("engine.execute", json!({"command": "app.agentSettings", "params": {"connectAgents": true}})),
            )
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !client.is_finished() && std::time::Instant::now() < deadline {
            app.logic(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (stranger, outside_save, inside_save, shot, folders, settings, consent) = client.join().unwrap();
        assert_eq!(stranger["ok"], false, "{stranger}");
        assert_eq!(outside_save["ok"], false, "saved outside the agent folder: {outside_save}");
        assert!(outside_save["error"].as_str().unwrap().contains("outside the write root"), "{outside_save}");
        assert_eq!(inside_save["ok"], true, "{inside_save}");
        assert!(save_in.exists() && !save_out.exists());
        assert_eq!(shot["ok"], false, "a screenshot was let out of the agent folder: {shot}");
        assert!(folders["result"]["write_folder"].as_str().is_some_and(|f| f.ends_with("Agents")), "{folders}");
        assert_eq!(settings["ok"], false, "an agent changed its own folders: {settings}");
        assert_eq!(consent["ok"], false, "an agent granted itself access: {consent}");
        assert!(!app.agents().unwrap().consent(), "an agent's request let agents in");
        // The person's own runs are not confined.
        assert!(app.run("file.save", json!({"path": save_out})).is_ok());
    }

    #[test]
    fn only_the_person_changes_the_agent_settings() {
        let dir = tempfile::tempdir().unwrap();
        let agents = agents(dir.path(), AgentSwitch::fixed(true, true));
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default()).with_agents(agents);
        let change = json!({"writeRoot": dir.path()});
        // Under an agent's folders (its request, or a click it queued on Preferences) the change is refused.
        let none = designcraft_engine::file_access::AutomationRoots::none();
        assert!(designcraft_engine::file_access::confine(Some(&none), || app.run(SETTINGS_COMMAND, change.clone())).is_err());
        assert!(app.agents().unwrap().settings().write_root.is_empty());
        app.run(SETTINGS_COMMAND, change).unwrap();
        assert!(!app.agents().unwrap().settings().write_root.is_empty(), "the person's change was not saved");
        // No command grants agents access, not even on the unconfined `--control` channel: only the
        // person's click on Preferences does, and never under an agent's folders.
        assert!(app.run(SETTINGS_COMMAND, json!({"connectAgents": true})).is_err());
        assert!(app.run(SETTINGS_COMMAND, json!({"allowAgentControl": false})).is_err());
        let agents = app.agents_mut().unwrap();
        assert!(designcraft_engine::file_access::confine(Some(&none), || agents.set_consent(true, false)).is_err());
        assert!(!agents.consent(), "an agent's queued click let agents in");
        assert!(designcraft_engine::file_access::confine(Some(&none), || agents.set_allow_agent_control(false, false)).is_err());
        // A click the `--control` channel queued is not the person's either.
        assert!(agents.set_consent(true, true).is_err());
        assert!(!agents.consent(), "a `--control` click let agents in");
        assert!(agents.set_allow_agent_control(false, true).is_err());
        assert!(agents.settings().allow_agent_control, "a `--control` click changed Allow Agent Control");
        agents.set_consent(true, false).unwrap();
        assert!(agents.consent(), "the person's click was not saved");
    }

    #[test]
    fn a_save_that_waits_for_the_link_checks_stays_in_the_agents_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.designcraft");
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let uid = app.session.active().unwrap().uid;
        let target = path.clone();
        let save = move |app: &mut crate::DesignApp| app.run("file.save", json!({"path": target}));
        // Asked for under an agent's folders (none here), it runs after them, on a later frame.
        app.waiting_save =
            Some(crate::WaitingSave { uid, roots: Some(designcraft_engine::file_access::AutomationRoots::none()), save: Box::new(save) });
        app.run_waiting_save(true);
        assert!(!path.exists(), "a deferred agent save was written outside its folders");
    }

    #[test]
    fn a_persons_waiting_save_is_not_held_to_an_agents_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mine.designcraft");
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        let uid = app.session.active().unwrap().uid;
        let target = path.clone();
        let save = move |app: &mut crate::DesignApp| app.run("file.save", json!({"path": target}));
        app.waiting_save = Some(crate::WaitingSave { uid, roots: None, save: Box::new(save) });
        // It resumes while an agent's queued input is applied, inside that agent's folders.
        let agent = designcraft_engine::file_access::AutomationRoots::none();
        designcraft_engine::file_access::confine(Some(&agent), || app.run_waiting_save(true));
        assert!(path.exists(), "the person's save was held to the agent's folders");
    }

    #[test]
    fn input_an_agent_queues_stays_in_its_folders_until_it_is_applied() {
        let ctx = crate::test_window::context();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        let scope = Arc::new(AgentScope { roots: designcraft_engine::file_access::AutomationRoots::none(), folders: json!({}) });
        let (tx, _rx) = std::sync::mpsc::channel();
        let key = ControlRequest::for_agent("ui.key".into(), json!({"key": "a"}), tx, scope);
        app.handle_control(&ctx, &key);
        assert!(app.agent_input_roots.is_some(), "the agent's key press would run outside its folders");
        app.control_synthetic.clear();
        app.release_agent_input();
        assert!(app.agent_input_roots.is_none(), "the person's input stays confined after the agent's was applied");
    }

    /// One frame of the window: the input hook, which runs the commands the last frame's menu rows fired, then the pass,
    /// which fires `row` as a menu row chosen in it does.
    fn frame(app: &mut crate::DesignApp, ctx: &egui::Context, row: Option<craft_keymap::CommandRef>) {
        use craft_ui::runtime::commands::{FireSource, fire};
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
        let mut input = egui::RawInput { screen_rect: Some(screen), max_texture_side: Some(8192), ..Default::default() };
        app.raw_input_hook(ctx, &mut input);
        let mut row = row;
        let mut out = ctx.run_ui(input, |ui| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
            if let Some(row) = row.take() {
                assert!(fire(ui.ctx(), row, FireSource::Menu), "the menu row fired nothing");
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn a_menu_row_an_agent_chooses_stays_in_its_folders() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = crate::test_window::context();
        let mut app = crate::DesignApp::new(designcraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        for _ in 0..3 {
            frame(&mut app, &ctx, None);
        }
        let save = |path: &std::path::Path| craft_keymap::CommandRef::with_params("file.save", json!({"path": path}));

        let agents = dir.path().join("agent.designcraft");
        let scope = Arc::new(AgentScope { roots: designcraft_engine::file_access::AutomationRoots::none(), folders: json!({}) });
        let (tx, _rx) = std::sync::mpsc::channel();
        app.handle_control(&ctx, &ControlRequest::for_agent("ui.key".into(), json!({"key": "a"}), tx, scope));
        frame(&mut app, &ctx, Some(save(&agents)));
        assert!(app.agent_input_roots.is_none(), "the agent's input was applied in that frame");
        frame(&mut app, &ctx, None);
        assert!(!agents.exists(), "the row the agent chose saved outside its folders");

        // A menu can run a row one pass after the key that chose it.
        let scope = Arc::new(AgentScope { roots: designcraft_engine::file_access::AutomationRoots::none(), folders: json!({}) });
        let (tx, _rx) = std::sync::mpsc::channel();
        app.handle_control(&ctx, &ControlRequest::for_agent("ui.key".into(), json!({"key": "a"}), tx, scope));
        frame(&mut app, &ctx, None);
        frame(&mut app, &ctx, Some(save(&agents)));
        frame(&mut app, &ctx, None);
        assert!(!agents.exists(), "the row that ran one pass late saved outside the agent's folders");

        let persons = dir.path().join("person.designcraft");
        frame(&mut app, &ctx, Some(save(&persons)));
        frame(&mut app, &ctx, None);
        assert!(persons.exists(), "a row the person chose later was held to the agent's folders");
    }
}
