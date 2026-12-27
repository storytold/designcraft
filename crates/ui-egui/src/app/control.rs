use super::{ControlRequest, DesignApp, Receiver};

impl DesignApp {
    pub fn with_control(mut self, rx: Receiver<ControlRequest>) -> Self {
        self.control_rx = Some(rx);
        self
    }

    /// Lets agents into this window while the ArtCraft Launcher's switch names DesignCraft.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_agents(mut self, agents: crate::agents::Agents) -> Self {
        self.agents = Some(agents);
        self
    }

    /// The agents link, for the Agents page of Preferences.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn agents(&self) -> Option<&crate::agents::Agents> {
        self.agents.as_ref()
    }

    /// The agents link, for `app.agentSettings`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn agents_mut(&mut self) -> Option<&mut crate::agents::Agents> {
        self.agents.as_mut()
    }

    /// Agent input has all been applied: what runs next is the person's again.
    pub(crate) fn release_agent_input(&mut self) {
        if self.agent_input_roots.is_some() && !self.synthetic_input_pending() {
            self.agent_input_roots = None;
        }
    }

    /// Defer control commands while host-order input is pending; otherwise handle replies and screenshot admission.
    pub(super) fn drain_control(&mut self, ctx: &egui::Context) {
        // The launcher's switch and the agent settings: the agents channel starts, moves or stops.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(agents) = self.agents.as_mut() {
            agents.sync(&craft_ui::runtime::windows::WindowHost::of(ctx));
        }
        // An injected batch may still be waiting in the host's pending raw input. Running another
        // control command now could switch documents or dialogs under it, so keep the channel
        // queued until a settled UI pass has taken the batch.
        if self.host_order_pending() {
            return;
        }
        let rx = self.control_rx.take();
        while !self.host_order_pending() {
            let req = match rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                Some(req) => req,
                None => match self.next_agent_request() {
                    Some(req) => req,
                    None => break,
                },
            };
            self.handle_control(ctx, &req);
        }
        self.control_rx = rx;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn next_agent_request(&mut self) -> Option<ControlRequest> {
        self.agents.as_mut()?.next_request()
    }

    #[cfg(target_arch = "wasm32")]
    fn next_agent_request(&mut self) -> Option<ControlRequest> {
        None
    }

    /// Runs one request and sends or parks its reply. An agent's request runs inside its agent
    /// folders, and input it queues keeps them until a UI pass has applied it.
    pub(crate) fn handle_control(&mut self, ctx: &egui::Context, req: &ControlRequest) {
        let reply = req.reply.clone();
        let roots = req.agent.as_ref().map(|scope| scope.roots.clone());
        let queued = self.control_synthetic.len();
        let outcome = designcraft_engine::file_access::confine(roots.as_ref(), || crate::control::handle(self, ctx, req));
        if roots.is_some() && self.control_synthetic.len() > queued {
            self.agent_input_roots = roots;
        }
        match outcome {
            crate::control::Outcome::Done(v) => {
                let _ = reply.send(v);
            }
            crate::control::Outcome::Screenshot { path, inline } => {
                if let Err(e) = self.admit_screenshot_as(path, inline, reply.clone()) {
                    let _ = reply.send(e);
                }
            }
        }
    }
}
