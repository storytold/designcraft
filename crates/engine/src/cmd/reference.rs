//! The command reference page for the user docs, written from the registry by
//! `cargo xtask commands`, for example before a release. The page can lag behind the registry;
//! `designcraft-cli commands` always lists the commands of the installed version.

use std::collections::BTreeMap;

use super::{CommandSpec, command_specs};

/// Where the page lives, relative to the workspace root.
pub const PATH: &str = "docs/user/reference/commands.md";

const HEADER: &str = "---
title: Command reference
description: Every command DesignCraft scripts, the command line and AI assistants can run, with its parameters.
order: 10
---

<!-- Generated from the command registry by `cargo xtask commands`. Edit the command's `params` text in crates/engine/src/cmd, not this page. -->

Every command that a script, `designcraft-cli` or an AI assistant can run on a document, grouped by the first part of its id. [Automate DesignCraft with scripts](../guides/scripting.md) shows how to run them. The open DesignCraft window has more commands of its own, with ids that start with `app.`, `view.` or `window.`. A script run in the window can use those too, but this page doesn't list them.

This page is generated from DesignCraft's source code and can list commands that are newer than your installed version. To see the commands your version has, run `designcraft-cli commands`, or `designcraft-cli describe COMMAND` for one command.

How to read an entry:

- The heading is the command id, the name a script uses.
- Next come the label the app shows, the menu it is in and its shortcut, when it has them.
- The code block lists the parameters, written as `{name: type, ...}`. A `?` after a name means the parameter is optional, and `a | b` means one or the other.
- Lengths and positions are in points (72 pt = 1 in).

";

/// The whole page: a contents list of the id groups, then one section per group with an entry
/// for each command, sorted by id so a new command changes only its own lines.
pub fn markdown() -> String {
    markdown_from_specs(command_specs().iter())
}

fn markdown_from_specs<'a>(specs: impl Iterator<Item = &'a CommandSpec>) -> String {
    // The reference describes the source, not just the commands installed on this host.
    // Keep the CUPS-only command here even when the runtime registry does not include it.
    let printer_media = super::print::printer_media_spec();
    let mut groups: BTreeMap<&str, Vec<&CommandSpec>> = BTreeMap::new();
    for c in specs {
        groups.entry(group(c.id)).or_default().push(c);
    }
    let file = groups.entry(group(printer_media.id)).or_default();
    if !file.iter().any(|c| c.id == printer_media.id) {
        file.push(&printer_media);
    }
    for list in groups.values_mut() {
        list.sort_by_key(|c| c.id);
    }
    let mut out = String::from(HEADER);
    out.push_str("## Contents\n\n");
    // No per-group counts: two PRs adding commands to one group would both edit that line.
    for g in groups.keys() {
        out.push_str(&format!("- [{g}](#{})\n", g.to_lowercase()));
    }
    for (g, list) in &groups {
        out.push_str(&format!("\n## {g}\n"));
        for c in list {
            entry(&mut out, c);
        }
    }
    out
}

/// The group heading a command goes under: its id up to the first dot.
fn group(id: &str) -> &str {
    id.split('.').next().unwrap_or(id)
}

fn entry(out: &mut String, c: &CommandSpec) {
    out.push_str(&format!("\n### `{}`\n\n", c.id));
    let mut line = vec![format!("**{}**", inline(c.label))];
    if !c.menu.is_empty() {
        line.push(format!("menu: {}", inline(&c.menu.join(" › "))));
    }
    if let Some(sc) = c.shortcut {
        line.push(format!("shortcut: `{sc}`"));
    }
    out.push_str(&line.join(" · "));
    out.push('\n');
    let params = c.params.trim();
    if params.is_empty() {
        out.push_str("\nNo parameters.\n");
    } else {
        // A fence longer than any run of backticks in the text, so the text can't close it.
        let fence = "`".repeat(longest_backtick_run(params).max(2) + 1);
        out.push_str(&format!("\n{fence}text\n{params}\n{fence}\n"));
    }
}

/// Label and menu text as Markdown that shows it literally.
fn inline(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|') {
            s.push('\\');
        }
        s.push(ch);
    }
    s
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_reference_keeps_cups_printer_media_on_every_host() {
        let md = super::markdown();
        // Simulate the non-Unix registry even when this test runs on Unix.
        let without_media = super::command_specs().iter().filter(|c| c.id != "file.printerMedia");
        assert_eq!(super::markdown_from_specs(without_media), md);
        assert_eq!(md.matches("### `file.printerMedia`").count(), 1);
        let start = md.find("### `file.printerMedia`").unwrap();
        let end = md.find("### `file.printerOptions`").unwrap();
        let entry = &md[start..end];
        assert!(entry.contains("**Printer Paper Sizes**") && entry.contains("{printer}"));
        // The docs-only entry must not advertise an unavailable command in the live registry.
        assert_eq!(super::command_specs().iter().any(|c| c.id == "file.printerMedia"), cfg!(unix));
    }
}
