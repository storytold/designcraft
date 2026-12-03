//! Where MCP tool calls end up: a control-channel method call.
//!
//! The channel the app opens for agents ([`Remote::agents`]) authenticates each connection with the
//! challenge handshake: the app proves it holds the agent token before the client sends its own
//! proof, so the token never crosses the wire and a program that took a stale port learns nothing
//! derived from it.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::{Value, json};

/// Something that answers control-channel methods (`engine.execute`, `document.inspect`,
/// `ui.pointer`, `ui.render`, …). See `designcraft_ui_egui::control` for the full list.
pub trait Backend {
    /// Call one method. `Ok` carries the `result`, `Err` the error message.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
    /// True when a real UI is attached (`ui.screenshot`, `ui.click`, dialogs… work).
    fn has_ui(&self) -> bool;
    /// Write `bytes` to the file at `path` for a tool that was asked to keep a file (the PNG of
    /// `render_page`). A backend that confines file access (see [`crate::Headless`]) applies it
    /// here too.
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        designcraft_engine::io::write_file(path, bytes)
    }
    /// Short human description ("headless", "connected to 127.0.0.1:7979").
    fn describe(&self) -> String;
    /// Whether a screenshot without a `path` comes back in the reply (`ui.screenshot {inline}`)
    /// rather than through a file the app writes for this process to read.
    fn screenshot_inline(&mut self) -> Result<bool, String> {
        Ok(false)
    }
}

/// A running DesignCraft app, reached through its loopback control port.
pub struct Remote {
    addr: String,
    conn: Option<(BufReader<TcpStream>, TcpStream)>,
    next_id: u64,
    /// The agent token of the window's agents channel; `None` for `--control`, which has none.
    token: Option<String>,
    /// The longest request line the app accepts; `None`: the app's own limit decides.
    max_request: Option<usize>,
}

impl Remote {
    /// Connect to `addr` (`127.0.0.1:7979`), failing fast when nothing is listening.
    pub fn connect(addr: &str) -> std::io::Result<Self> {
        let mut r = Self { addr: addr.to_string(), conn: None, next_id: 1, token: None, max_request: None };
        r.reconnect()?;
        Ok(r)
    }

    /// The open window's agents channel on `127.0.0.1:port`, signed in with `token` (from the
    /// connection file's token file) through the challenge handshake, now and on every reconnect.
    pub fn agents(port: u16, token: String) -> std::io::Result<Self> {
        let max_request = Some(craft_automation::security::MAX_REQUEST_BYTES);
        let mut r = Self { addr: format!("127.0.0.1:{port}"), conn: None, next_id: 1, token: Some(token), max_request };
        r.reconnect()?;
        Ok(r)
    }

    /// The challenge handshake: `auth.challenge` with our nonce, check the app's proof, then send
    /// ours. Nothing derived from the token goes to a listener that can't prove it holds it.
    fn sign_in(&mut self, token: &str) -> std::io::Result<()> {
        use craft_automation::security::{self, ProofRole};
        let failed = |e: security::AutomationError| std::io::Error::other(e.to_string());
        let client_nonce = security::generate_nonce().map_err(failed)?;
        let challenge = self
            .handshake_step(security::CHALLENGE_METHOD, json!({"clientNonce": client_nonce}))?
            .map_err(|e| std::io::Error::other(format!("{} refused challenge authentication ({e}); the agent token was not used", self.addr)))?;
        let field = |key: &str| challenge.get(key).and_then(Value::as_str).filter(|v| security::is_hex256(v)).map(str::to_owned);
        let (Some(server_nonce), Some(server_proof)) = (field("serverNonce"), field("serverProof")) else {
            return Err(std::io::Error::other(format!("{} answered the challenge without a proof; the agent token was not used", self.addr)));
        };
        if !security::proof_matches(token, ProofRole::Server, &client_nonce, &server_nonce, &server_proof) {
            return Err(std::io::Error::other(format!("{} could not prove it holds DesignCraft's agent token; nothing was sent to it", self.addr)));
        }
        let proof = security::handshake_proof(token, ProofRole::Client, &client_nonce, &server_nonce).map_err(failed)?;
        self.handshake_step(security::AUTH_METHOD, json!({"proof": proof}))?
            .map_err(|e| std::io::Error::other(format!("DesignCraft refused the agent token: {e}")))?;
        Ok(())
    }

    /// One handshake request (id 0) and its reply: `Err` when the connection failed, `Ok(Err)`
    /// when the app answered with an error.
    fn handshake_step(&mut self, method: &str, params: Value) -> std::io::Result<Result<Value, String>> {
        let reply = self.roundtrip(&json!({"id": 0, "method": method, "params": params}).to_string())?;
        let v: Value = serde_json::from_str(reply.trim()).map_err(|e| std::io::Error::other(format!("bad reply from app: {e}")))?;
        Ok(if v.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(v.get("result").cloned().unwrap_or(Value::Null))
        } else {
            Err(v.get("error").and_then(Value::as_str).unwrap_or("error").to_string())
        })
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }

    fn reconnect(&mut self) -> std::io::Result<()> {
        self.conn = None;
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, format!("cannot resolve {}", self.addr));
        for sa in self.addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&sa, Duration::from_millis(800)) {
                Ok(s) => {
                    s.set_nodelay(true).ok();
                    // The app answers within 60 s (its own timeout); leave headroom.
                    s.set_read_timeout(Some(Duration::from_secs(90))).ok();
                    let read = s.try_clone()?;
                    self.conn = Some((BufReader::new(read), s));
                    if let Some(token) = self.token.clone()
                        && let Err(e) = self.sign_in(&token)
                    {
                        self.conn = None;
                        return Err(e);
                    }
                    return Ok(());
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn prepare_connection(&mut self) -> std::io::Result<()> {
        if let Some((reader, writer)) = self.conn.take() {
            writer.set_nonblocking(true)?;
            let probe = writer.peek(&mut [0]);
            writer.set_nonblocking(false)?;
            let live = match probe {
                Ok(0) => false,
                Ok(_) => true,
                Err(e) => e.kind() == std::io::ErrorKind::WouldBlock,
            };
            if live {
                self.conn = Some((reader, writer));
            }
        }
        if self.conn.is_none() {
            self.reconnect()?;
        }
        Ok(())
    }

    fn roundtrip(&mut self, line: &str) -> std::io::Result<String> {
        let Some((reader, writer)) = self.conn.as_mut() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotConnected, "not connected"));
        };
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        let mut reply = String::new();
        if reader.read_line(&mut reply)? == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "control channel closed"));
        }
        Ok(reply)
    }
}

impl Backend for Remote {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let line = json!({"id": id, "method": method, "params": params}).to_string();
        if let Some(max) = self.max_request.filter(|max| line.len() > *max) {
            return Err(format!(
                "the request is larger than the {max} bytes the DesignCraft window accepts from agents; nothing was sent: split it into smaller calls"
            ));
        }
        if let Err(e) = self.prepare_connection() {
            self.conn = None;
            return Err(format!("DesignCraft app at {} is not reachable: {e}; nothing was sent", self.addr));
        }
        let reply = match self.roundtrip(&line) {
            Ok(r) => r,
            Err(e) => {
                self.conn = None;
                return Err(format!("DesignCraft app at {}: {e}; operation may have completed; inspect state before retrying", self.addr));
            }
        };
        let v: Value = serde_json::from_str(reply.trim()).map_err(|e| format!("bad reply from app: {e}"))?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(v.get("result").cloned().unwrap_or(Value::Null))
        } else {
            Err(v.get("error").and_then(Value::as_str).unwrap_or("unknown error").to_string())
        }
    }

    fn has_ui(&self) -> bool {
        true
    }

    /// On the agents channel, a file kept for a tool (the PNG of `render_page`) stays inside the
    /// folders the window gives agents, as the window's own commands do.
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        if self.token.is_none() {
            return designcraft_engine::io::write_file(path, bytes);
        }
        let answer = self.call(crate::agents::FOLDERS_METHOD, json!({}))?;
        let folder = |key: &str| answer.get(key).and_then(Value::as_str).map(std::path::PathBuf::from);
        let mut folders = craft_control::agents::AgentFolders::default();
        folders.read = folder("read_folder");
        folders.write = folder("write_folder");
        let roots = crate::agents::roots_for(&folders, designcraft_engine::profile::settings_dir().as_deref())?;
        // The command's own write roots (`--automation-write-root`) still apply: the window's
        // folders narrow what this process may write, they don't widen it.
        if let Some(command) = designcraft_engine::file_access::current() {
            command.check(path, designcraft_engine::file_access::Access::Write)?;
        }
        designcraft_engine::file_access::confine(Some(&roots), || designcraft_engine::io::write_file(path, bytes))
    }

    fn screenshot_inline(&mut self) -> Result<bool, String> {
        Ok(self.token.is_some())
    }

    fn describe(&self) -> String {
        if self.token.is_some() {
            format!("the open DesignCraft window (agents channel at {})", self.addr)
        } else {
            format!("connected to the DesignCraft app at {}", self.addr)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn closed_remote() -> (Remote, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut remote = Remote::connect(&addr).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let server = std::thread::spawn(move || {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], "document.inspect");
            writeln!(stream, "{}", json!({"id": request["id"], "ok": true, "result": null})).unwrap();
            stream.shutdown(std::net::Shutdown::Both).unwrap();
            drop(listener);
        });
        assert_eq!(remote.call("document.inspect", json!({})), Ok(Value::Null));
        server.join().unwrap();
        let stream = &remote.conn.as_ref().unwrap().1;
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!(stream.peek(&mut [0]).unwrap(), 0, "FIN must be observable before the next call");
        (remote, addr)
    }

    #[test]
    fn remote_executes_once_when_app_restarts_between_calls() {
        let (mut remote, addr) = closed_remote();
        let listener = TcpListener::bind(&addr).unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            return 0;
                        }
                        std::thread::yield_now();
                    }
                    Err(e) => panic!("accept failed: {e}"),
                }
            };
            // The listener polls accept, and accepted sockets can inherit its nonblocking mode. The
            // connection blocks with timeouts while waiting for its requests.
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut applied = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                let request: Value = serde_json::from_str(&line).unwrap();
                match request["method"].as_str().unwrap() {
                    "engine.execute" => {
                        assert_eq!(request["params"]["command"], "frame.create");
                        applied += 1;
                    }
                    "document.inspect" => {}
                    method => panic!("unexpected method: {method}"),
                }
                writeln!(stream, "{}", json!({"id": request["id"], "ok": true, "result": {"applied": applied}})).unwrap();
                if request["method"] == "document.inspect" {
                    return applied;
                }
            }
        });

        let result = remote.call("engine.execute", json!({"command": "frame.create", "params": {"rect": [0, 0, 100, 100]}}));
        let inspected = match &result {
            Ok(_) => remote.call("document.inspect", json!({})),
            Err(_) => Err("edit failed".to_string()),
        };
        let applied = server.join().unwrap();

        assert_eq!(result, Ok(json!({"applied": 1})), "the first edit after restart must succeed");
        assert_eq!(inspected, Ok(json!({"applied": 1})));
        assert_eq!(applied, 1);
    }

    #[test]
    fn remote_reports_nothing_sent_when_reconnect_has_no_listener() {
        let (mut remote, _addr) = closed_remote();

        let error = remote.call("engine.execute", json!({"command": "frame.create", "params": {}})).unwrap_err();

        assert!(error.contains("not reachable"), "{error}");
        assert!(error.contains("nothing was sent"), "{error}");
        assert!(!error.contains("operation may have completed"), "{error}");
    }

    #[test]
    fn remote_does_not_replay_when_reply_is_lost() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let first = {
                let (stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["method"], "engine.execute");
                assert_eq!(request["params"]["command"], "frame.create");
                request
            };
            let mut applied = 1;
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                let request: Value = serde_json::from_str(&line).unwrap();
                if request == first {
                    applied += 1;
                    writeln!(stream, "{}", json!({"id": request["id"], "ok": true, "result": {"applied": applied}})).unwrap();
                } else {
                    assert_eq!(request, json!({"id": 2, "method": "document.inspect", "params": {}}));
                    writeln!(stream, "{}", json!({"id": request["id"], "ok": true, "result": {"applied": applied}})).unwrap();
                    return applied;
                }
            }
        });
        let mut remote = Remote::connect(&addr).unwrap();

        let result = remote.call("engine.execute", json!({"command": "frame.create", "params": {"rect": [0, 0, 100, 100]}}));
        let next = remote.call("document.inspect", json!({}));
        let applied = server.join().unwrap();

        assert_eq!(applied, 1, "lost reply must not replay the applied edit; client returned {result:?}");
        assert!(result.unwrap_err().contains("operation may have completed"), "lost reply must report an uncertain outcome");
        assert_eq!(next, Ok(json!({"applied": 1})), "the next explicit request must reconnect successfully");
    }
}
