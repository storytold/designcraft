# Wingman in DesignCraft

Enable **Preferences → Interface → Show Wingman pane**, then select **Wingman** beside the window controls. Open a layout to use its document tools.

From this app checkout, run `cargo build --release`. Cargo includes Wingman when `../craft-ai-integrations/integrations/wingman` is present; without it the same command builds the regular app. No feature flag, model server, or prebuilt Wingman binary is required to build.

The companion checkout contains this editor’s tool guide at `integrations/wingman/editors/designcraft/docs/wingman.md`.
