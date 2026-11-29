# Wingman

Enable **Show Wingman pane** in **Preferences → Interface**, then select **Wingman** in the desktop app’s top bar. Drag the pane’s left edge to resize it.

Use `@document`, `@selection`, `@layers` or `@swatches` to attach live context. Wingman can list a spread’s frames and their linked story IDs, read a story, format a text range, style frame outlines, group or resize frames, and insert pages. Page and spread indices start at zero. Frame rectangles are `[left, top, right, bottom]` in points. Story offsets are UTF-8 bytes, so a read returns the exact next offset for selecting or replacing text.

For example: “On the first spread, find the frame containing ‘Spring collection’, center that paragraph, and move the frame 12 points down.”

Read-only access inspects the open document. In edit mode, changes use the same undo history as manual edits. With an image-capable model, an approved preview renders the page in view up to 1024 pixels on its longest edge; it never captures the desktop.

Open the configuration from the pane to choose an endpoint and model. `wingman.json` lives in this app’s settings directory, separate from other editors and Nightly profiles. See the [shared Wingman guide](../vendor/craft-wingman/README.md) for configuration, access modes and approvals.
