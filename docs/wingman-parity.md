# Wingman capability map — DesignCraft

[Guide](wingman.md) · [Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

**Live references:** `@document`, `@selection`, `@layers`, `@swatches`. Type a reference in the composer to include it in the request.

| Editor workflow | What Wingman can do | Relevant tools |
| --- | --- | --- |
| Frames and layers | Add a frame or layer; inspect the active selection before changing it. | `create_frame`, `create_layer`, `inspect_context` |
| Typography and appearance | Style a text range, stroke selected frames and inspect page colors. | `format_text`, `stroke_frames` |
| Native design tools | Find document commands for tables, Pathfinder, styles or guides and apply their declared arguments. | `find_design_command`, `read_design_command`, `edit_design_command` |
| Placed artwork | Use the normal picker to place external artwork; the agent can subsequently act on its frame. | Editor UI |

**Try it:** “Create two frames, set their strokes, align them and inspect the active page. Undo the edits using the normal document history.”

## Maintaining the contract

From this checkout, run `cargo test --locked -p designcraft-ui-egui --lib wingman`. The parity fixture compares this editor’s advertised tools with the command index and checks the documented access classifications as well as the native command IDs and their access levels. Update both when deliberately changing the contract. No provider, credentials, or sibling checkout is needed for the fixture.
