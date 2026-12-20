//! Paragraph / character styles and swatches.

use designcraft_color::{Swatch, SwatchValue};
use designcraft_doc::{CharAttrs, CharacterStyle, Effects, Item, ObjectStyle, ParaAttrs, ParagraphStyle, Styles};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, has_text_or_frames, has_text_or_selection, ok, str_param};
use crate::{Result, Session};

mod color;
pub(crate) mod copies;
pub(crate) mod delete;
mod groups;
pub(crate) mod kinds;
mod object;
mod paragraph;
mod save;
pub(crate) mod shortcut;
mod sort;
mod swatches;

use color::{apply_color, apply_gradient, sample_color};
pub(crate) use object::follow_style as follow_object_style;
use object::{apply_object, clear_object_overrides, create_object, delete_object, duplicate_object, edit_object};
use paragraph::{apply_char, apply_para, create_char, create_para, delete_char, delete_para, edit_char, edit_para, export_tag_key, redefine};
pub(crate) use paragraph::{apply_char_style, apply_para_style, check_grep_styles, grep_style_warnings};
use save::save_styles;
pub(crate) use shortcut::drop_adopted_taken as drop_adopted_taken_shortcuts;
pub(crate) use shortcut::drop_taken as drop_taken_shortcuts;
pub use swatches::parse_color;
use swatches::{add_to_swatches, create_swatch, load_swatches, new_swatch, save_swatches, swatch_options};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "style.compositeFont.list", "List Composite Fonts", [], None, "{} → composite font definitions", has_doc, |s, _| {
            serde_json::to_value(&s.doc()?.doc.styles.composite_fonts).map_err(|e| bad("style.compositeFont.list", e.to_string()))
        }),
        cmd!(
            "style.compositeFont.set",
            "Set Composite Font",
            [],
            None,
            "{name, entries: [{name?, characters?, family, style?, relativeSize?, horizontalScale?, verticalScale?, baselineShift?, scaleOption?}]} — replaces a composite font definition; empty characters selects the base entry",
            has_doc,
            |s, p| {
                let f: designcraft_doc::cjk::CompositeFont =
                    serde_json::from_value(p.clone()).map_err(|e| bad("style.compositeFont.set", e.to_string()))?;
                if f.name.trim().is_empty()
                    || f.entries.is_empty()
                    || f.entries.len() > 1024
                    || !f.entries.iter().any(|e| e.characters.is_empty())
                    || f.entries.iter().any(|e| {
                        e.family.trim().is_empty()
                            || ![e.relative_size, e.horizontal_scale, e.vertical_scale].iter().all(|v| v.is_finite() && *v > 0.0 && *v <= 100.0)
                            || !e.baseline_shift.is_finite()
                            || e.baseline_shift.abs() > 100.0
                    })
                {
                    return Err(bad("style.compositeFont.set", "invalid name, base entry, font, scale or baseline shift"));
                }
                s.edit(|d, _| {
                    let fonts = &mut d.styles_mut().composite_fonts;
                    if let Some(old) = fonts.iter_mut().find(|old| old.name == f.name) {
                        *old = f.clone();
                    } else {
                        fonts.push(f.clone());
                    }
                    Ok(json!({"name": f.name}))
                })
            }
        ),
        cmd!(
            "style.exportTag",
            "Export Tagging",
            [],
            None,
            "{style, character?: bool, tag?: p|h1…h6|blockquote|pre|li|… (span|em|strong|code|sup|sub… for characters; \"\" = automatic), class?, split?: bool (paragraphs: Split Document, EPUB only)} → the tagging",
            has_doc,
            |s, p| {
                let name = str_param(p, "style").ok_or_else(|| bad("style.exportTag", "`style` required"))?.to_string();
                let character = p.get("character").and_then(Value::as_bool).unwrap_or(false);
                let exists = if character { s.doc()?.doc.styles.char_style(&name).is_some() } else { s.doc()?.doc.styles.para(&name).is_some() };
                if !exists {
                    return Err(bad("style.exportTag", format!("no style `{name}`")));
                }
                let key = export_tag_key(!character, &name);
                let (tag, class) = (str_param(p, "tag").map(str::to_string), str_param(p, "class").map(str::to_string));
                let split = p.get("split").and_then(Value::as_bool);
                if character && split == Some(true) {
                    return Err(bad("style.exportTag", "`split` is for paragraph styles"));
                }
                s.edit(|d, _| {
                    let st = d.styles_mut();
                    let e = st.export_tags.entry(key.clone()).or_default();
                    if let Some(t) = tag.clone() {
                        e.tag = t;
                    }
                    if let Some(c) = class.clone() {
                        e.class = c;
                    }
                    if let Some(v) = split {
                        e.split = v;
                    }
                    let out = serde_json::to_value(&*e).unwrap_or_default();
                    if *e == designcraft_doc::ExportTag::default() {
                        st.export_tags.remove(&key);
                    }
                    Ok(out)
                })
            }
        ),
        cmd!("style.paragraph.apply", "Apply Paragraph Style", [], None, "{name, clearOverrides?: bool}", has_text_or_frames, apply_para),
        cmd!(
            "style.character.apply",
            "Apply Character Style",
            [],
            None,
            "{name, clearOverrides?: bool} — with a text selection or frames, applies the style; with only a caret, no edit is made: the style is kept for the next typed text",
            has_text_or_frames,
            apply_char
        ),
        cmd!(
            "style.paragraph.redefine",
            "Redefine Paragraph Style",
            [],
            None,
            "{name?} — incorporate the first selected paragraph/character's local formatting into its paragraph style; retain character styles; one undo step",
            has_text_or_frames,
            |s, p| redefine(s, p, true)
        ),
        cmd!(
            "style.character.redefine",
            "Redefine Character Style",
            [],
            None,
            "{name?} — incorporate the first selected character's local formatting into its character style without capturing paragraph attributes; one undo step",
            has_text_or_frames,
            |s, p| redefine(s, p, false)
        ),
        cmd!(
            "style.paragraph.create",
            "New Paragraph Style…",
            [],
            None,
            "{name, basedOn?, nextStyle?, para?: {paragraph attributes, as type.para names them: align, leftIndent, firstLineIndent, spaceBefore, spaceAfter, ignoreOpticalMargin, …; startAt?: null = continue numbering; grepStyles?: [{style, pattern}]: a pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; \"\" clears)}",
            has_doc,
            create_para
        ),
        cmd!(
            "style.paragraph.edit",
            "Paragraph Style Options…",
            [],
            None,
            "{name, rename?, basedOn?, nextStyle?: style | null ([Same style]), resetToBase?: bool (Reset To Base: the style sets nothing of its own; `para`/`chars` then apply over its Based On), para?: {paragraph attributes, as type.para names them: align, leftIndent, spaceBefore, ignoreOpticalMargin, …; ruleAbove?/ruleBelow?: only the named rule fields change; startAt?: null = continue numbering; kinsoku?: set | null (default rules); a grepStyles pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; \"\" clears)}",
            has_doc,
            edit_para
        ),
        cmd!(
            "style.paragraph.delete",
            "Delete Paragraph Style",
            [],
            None,
            "{name, replaceWith?, preserveFormatting?: bool (default true; applies with [No Paragraph Style]: the text keeps its look as local formatting)}",
            has_doc,
            delete_para
        ),
        cmd!(
            "style.character.create",
            "New Character Style…",
            [],
            None,
            "{name, basedOn?: style | \"[None]\", chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool (default false), shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; \"\" clears)} — if true, capture the first selected character's style/local overrides (caret: typing format), then overlay chars (null unsets); only explicit fill names are validated; paragraph formatting stays inherited; no text target: chars only → {name} (made unique)",
            has_doc,
            create_char
        ),
        cmd!(
            "style.character.edit",
            "Character Style Options…",
            [],
            None,
            "{name, rename?, basedOn?: style | \"[None]\" | null, chars?: {character attribute (as type.char names them: fontFamily, fontStyle, size, …): value | null (no longer set)}, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another style holds, Cmd and Ctrl counting as one; \"\" clears)} — renaming updates every use",
            has_doc,
            edit_char
        ),
        cmd!(
            "style.character.delete",
            "Delete Character Style",
            [],
            None,
            "{name, replaceWith?, preserveFormatting?: bool (default true; applies with [None])}",
            has_doc,
            delete_char
        ),
        cmd!(query "style.list", "List Styles", [], None, "{} → {paragraph, character, object, cell, table: style names; shortcuts: {paragraph, character, cell, table: {style name: chord}}, defaultTable: the table style new tables take; groups: {paragraph, character, object, cell, table: [group paths in tree order]}; defaults: {paragraph, character}: the styles new text takes}", has_doc, groups::list),
        cmd!(
            "style.sort",
            "Sort By Name",
            [],
            None,
            "{kind: paragraph|character|object|cell|table} — orders the list by name, case-insensitive (ties by byte order); built-in styles ([…]) stay first in their order, then ungrouped styles, then each group's styles among themselves; nothing changes when already sorted → {order: [names]}",
            has_doc,
            sort::sort
        ),
        cmd!(
            "style.object.apply",
            "Apply Object Style",
            [],
            None,
            "{name, ids?} — sets the style's fill, stroke, corners, effects and text frame General options on the items, and its paragraph styles on their text; records nothing when the items already have them",
            super::has_selection,
            apply_object
        ),
        cmd!(
            "style.object.create",
            "New Object Style…",
            [],
            None,
            "{name, fromSelection?: true (fill, stroke, corners, effects and text frame options of the first selected item), fill?: swatch | {swatch?, tint?}, stroke?: {swatch?, weight?, tint?, type?, …} (swatches must exist; tint and gapTint 0–1; unknown fill, stroke and stroke type keys are refused), corners?: {shape?, size?} | {corners: [{shape, size}] ×4}, paragraphStyle?: a paragraph style (null: none; the text of a frame the style is applied to takes it), applyNextStyle?: bool (each paragraph after the first takes the Next Style of the one before), textFrame?: {columns? (1–40), columnsKind?, gutter?, columnWidth?, balanceColumns?, inset?: [top, left, bottom, right] | one number for all four, verticalJustification?: top|center|bottom|justify, vjParagraphSpacingLimit?, ignoreWrap?} | null (Text Frame General Options, named as `document.inspect` names text frame options; lengths 0–15552 pt; other keys are refused; a frame keeps its baseline, auto-size and column rule settings; null: the style sets none), effects?: {dropShadow?, feather?, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?}, dropShadow?: {on?, color?, opacity? (0–1), angle?, globalLight?, distance?, size?, spread?}, feather?: width, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?} → {name} (made unique)",
            has_doc,
            create_object
        ),
        cmd!(
            "style.object.edit",
            "Object Style Options…",
            [],
            None,
            "{name, rename?: new name (every use follows), fill?: swatch | {swatch?, tint?} | null, stroke?: {swatch?, weight?, tint?, type?, …} | null (swatches must exist; tint and gapTint 0–1; unknown fill, stroke and stroke type keys are refused), corners?: {shape?: none|rounded|inverseRounded|inset|bevel|fancy, size?} | {corners: [{shape, size}] ×4} | null (null: the style no longer sets it; items keep theirs), paragraphStyle?: a paragraph style (null: none; the text of a frame the style is applied to takes it), applyNextStyle?: bool (each paragraph after the first takes the Next Style of the one before), textFrame?: {columns? (1–40), columnsKind?, gutter?, columnWidth?, balanceColumns?, inset?: [top, left, bottom, right] | one number for all four, verticalJustification?: top|center|bottom|justify, vjParagraphSpacingLimit?, ignoreWrap?} | null (Text Frame General Options, named as `document.inspect` names text frame options; lengths 0–15552 pt; other keys are refused; a frame keeps its baseline, auto-size and column rule settings; null: the style sets none), effects?: {…} | null (the style no longer sets effects), dropShadow?, feather?, innerShadow?, outerGlow?, innerGlow?, bevel?, satin?, gradientFeather?, directionalFeather?} — effect objects merge field by field into the style's effects (fields as in `document.inspect` item effects); values that aren't finite numbers are refused, the others clamped (opacities 0–1, sizes and distances ≥ 0); items using the style whose effects (fill, stroke, corners) match the style's (an item's defaults, when the style set none) take the new ones, items with their own keep them; the text of frames still in the old paragraph styles takes the new ones → {name, updated, restyled}",
            has_doc,
            edit_object
        ),
        cmd!(
            "style.object.delete",
            "Delete Object Style…",
            [],
            None,
            "{name, replaceWith?: an object style (default [None]: items keep their look and have no style; otherwise they take the style's settings), preserveFormatting?: true (false is not available yet)} — built-in styles (names in [brackets]) can't be deleted; styles based on it take its own base style; a default frame style naming it falls back to the replacement (or the built-in default for [None]) → {name, replacedWith, restyled}",
            has_doc,
            delete_object
        ),
        cmd!(
            "style.object.duplicate",
            "Duplicate Object Style",
            [],
            None,
            "{name, to?: the copy's name (default \"<name> copy\", made unique; not a [built-in] name)} — [None] can't be duplicated → {name}",
            has_doc,
            duplicate_object
        ),
        cmd!(
            "style.object.clearOverrides",
            "Clear Object Style Overrides",
            [],
            None,
            "{ids?} — each item takes its object style's fill, stroke, effects and text frame options again, and a text frame's story its paragraph style → {changed}",
            super::has_selection,
            clear_object_overrides
        ),
        cmd!(
            "swatch.create",
            "New Color Swatch…",
            [],
            None,
            "{name?, color: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, …}(0..1), spot?: bool} | {name? (\"New Gradient Swatch\"), gradient: {kind?: linear|radial, stops: [{location: 0–100, swatch?: a colour swatch's name | color?, opacity?: 0–100, midpoint?: 13–87}]}} → {name}",
            has_doc,
            create_swatch
        ),
        cmd!(
            "swatch.new",
            "New Swatch",
            [],
            None,
            "{swatch?: name, target?: fill|stroke} → {name} — the Swatches panel's New Swatch: `swatch` (default: the selection's fill or stroke) as a new swatch. An unnamed colour or gradient becomes a named one (a gradient: \"New Gradient Swatch\"), still applied; a named swatch is duplicated (\"… copy\"); with nothing selected and no `swatch`, a new colour swatch",
            has_doc,
            new_swatch
        ),
        cmd!(
            "object.gradient",
            "Gradient",
            [],
            None,
            "{kind?: linear|radial, stops?: [{location: 0–100, color: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, …}(0..1) | swatch: a color swatch's name (as dropped on the Gradient panel: its color on screen, its inks in print), opacity?: 0–100, midpoint?: 13–87}], reverse?: bool, angle?: degrees, from?: [x,y], to?: [x,y] (spread coords: the Gradient Swatch tool's drag), target?: fill|stroke, cells?: bool, ids?} → {swatch, kind, stops: [{location, color, swatch?, opacity, midpoint}], cells?} — edits the fill's (or the stroke's) gradient (an unnamed gradient unless it equals a gradient swatch); `cells`: the selected table cells' fill (the first cell's gradient is edited; each cell gets the swatch at full tint and `angle` when given; no from/to, fill only)",
            |s| if s.active().is_some_and(|d| d.selection.cells.is_some()) { super::has_doc(s) } else { super::has_selection(s) },
            apply_gradient
        ),
        cmd!(
            "style.group",
            "Move to Group",
            [],
            None,
            "{kind?: paragraph|character|object|cell|table (default paragraph), names?: [style names], groups?: [group paths] (each moves with its styles and subgroups), group: \"Heads\" | \"Heads/Display\" | \"\" (out of any group; one leading or trailing \"/\" is dropped), before?: a style in the target group (the moved styles go just before it in the list)} — styles are named Group/Name; every use is renamed; a leaf name taken in the target gets \" 2\"; a group the styles leave stays, empty; built-in styles can't be grouped; one bad name refuses the whole call → {renamed: {old: new}}",
            has_doc,
            groups::group
        ),
        cmd!(
            "style.group.create",
            "New Style Group",
            [],
            None,
            "{kind: paragraph|character|object|cell|table, name?: group name (default the first free \"Style Group N\"), parent?: group path (\"\" the root), names?: [style names] (moved into the new group)} → {group, renamed: {old: new}}",
            has_doc,
            groups::create
        ),
        cmd!(
            "style.group.rename",
            "Rename Style Group",
            [],
            None,
            "{kind: paragraph|character|object|cell|table, group: path, to: the new last level} — every style and stored group under it is renamed → {group: new path, renamed: {old: new}}",
            has_doc,
            groups::rename
        ),
        cmd!(
            "style.setDefault",
            "Set Default Style",
            [],
            None,
            "{kind: paragraph|character, name} — the default style for new text, as `style.list` reports it (the character default is stored and listed, but new text doesn't take it yet); [No Paragraph Style] is refused → {name}",
            has_doc,
            groups::set_default
        ),
        cmd!(
            "style.duplicate",
            "Duplicate Style",
            [],
            None,
            "{kind, name? | names?: [style] | group?, to?: the copy's name or the group copy's path (default \"<leaf> copy\" beside the original, made unique; a missing group in it is created; not with names)} — [No Paragraph Style] and paragraph/character/object [None] can't be duplicated; a copy keeps the based-on, has no shortcut, takes the Export Tagging → {name} | {names: {old: new}} | {group, names: {old: new}}",
            has_doc,
            copies::duplicate
        ),
        cmd!(
            "style.copyToGroup",
            "Copy To Group",
            [],
            None,
            "{kind, names?: [style], groups?: [group], group: path (\"\" the root)} — copies have no link to the originals; a copied group arrives as a subgroup keeping its name; based-on and next style between styles copied together point at the copies; taken names get \" 2\"; all or nothing → {copied: {old: new}, groups: {old: new}}",
            has_doc,
            copies::copy_to_group
        ),
        cmd!(
            "style.delete",
            "Delete Style",
            [],
            None,
            "{kind, name? | names?: [style], replaceWith?: a style (default [Basic Paragraph] for paragraph, [Basic Table] for table, else [None]), preserveFormatting?: bool (default true; with [No Paragraph Style] / [None] / [Basic Table] as replacement, text keeps its look as local formatting and cells and tables keep the style's settings; false is refused for object styles)} — all or nothing; built-ins can't be deleted; a deleted style can't replace another → {deleted: [names], replacedWith: {name: replacement}}",
            has_doc,
            delete::delete
        ),
        cmd!(
            "style.group.delete",
            "Delete Style Group",
            [],
            None,
            "{kind, group, replaceWith?, replace?: {style: replacement}, preserveFormatting?: bool, preserve?: {style: bool}} — deletes every style in the group and its subgroups, each as style.delete does (replace[name], else replaceWith, else the default; preserve[name], else preserveFormatting), and every stored group under it; a replacement inside the group is refused → {deleted, replacedWith}",
            has_doc,
            delete::delete_group
        ),
        cmd!(
            noundo "style.save",
            "Save Styles…",
            [],
            None,
            "{path?, kinds?: [kind] (default all five), names?: {kind: [name]} (the kinds it names save only those styles, with the kind's built-ins; a kind not in `kinds` is refused)} — a .designcraft file with one empty page holding the chosen styles and everything they need, as Load Styles brings it: based-on chains, next styles, the character styles paragraph styles name, region cell styles, the paragraph styles of cell and object styles, swatches, numbered lists, composite fonts, mojikumi tables, export tags and their groups; `style.load` reads it → {path, styles: how many styles of those kinds it holds} or {base64}",
            has_doc,
            save_styles
        ),
        cmd!(
            "swatch.load",
            "Load Swatches…",
            [],
            None,
            "{path?|base64?, replace?: bool} — colour swatches from a swatch exchange (.ase) file; a name the file repeats gets a number (\"Red 2\") and an unnamed color is named by its value; names already in the document are kept unless `replace` → {added, replaced}",
            has_doc,
            load_swatches
        ),
        cmd!(
            noundo "swatch.save",
            "Save Swatches for Exchange…",
            [],
            None,
            "{path?, names?: [swatch names] (default: all colour swatches)} → {base64} or writes `path` (.ase)",
            has_doc,
            save_swatches
        ),
        cmd!(
            "object.color",
            "Apply Color",
            [],
            None,
            "{color: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, r,g,b|c,m,y,k|k}(0..1), target?: fill|stroke, text?: bool, cells?: bool, edges? (as table.setCell stroke edges), ids?} — an unnamed colour (not in the Swatches panel until Add to Swatches) on the selection (with nothing selected, the colour of new shapes); `text`: on the selected text, or the text of the selected frames (Formatting Affects Text); `cells`: with table cells selected, the cells' fill (target fill) or the chosen edges' stroke colour",
            has_doc,
            apply_color
        ),
        cmd!(
            "color.sample",
            "Sample Color (Eyedropper)",
            [],
            None,
            "{at: [x,y] (spread coords), spread?, target?: fill|stroke, ids?, matchFrom?: id} → {color: \"#rrggbb\", swatch, from: image id} — the Eyedropper on a placed image: the colour the page shows at the point as the canvas draws it in Normal view (an unnamed colour; Preview mode and Proof Colors are not followed, so non-printing objects over the image are sampled too) fills the selected text, else the selected objects. With no opaque image pixel there, `matchFrom` gives the object whose attributes apply instead (object.matchAttributes)",
            has_text_or_selection,
            sample_color
        ),
        cmd!(
            "swatch.addToSwatches",
            "Add to Swatches",
            [],
            None,
            "{swatch?: name (default: the selection's fill), target?: fill|stroke, name?: new name} — makes an unnamed colour a swatch",
            has_doc,
            add_to_swatches
        ),
        cmd!(
            "swatch.options",
            "Swatch Options…",
            [],
            None,
            "{name, to?: new name, nameWithValue?: bool, color?: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b]|{gray}(0..100), spot?: bool, tint?: 0–1 (tint swatches), base?: colour swatch (tint swatches)} → {name} — every use follows a rename; [None], [Registration], [Black] and [Paper] keep their names",
            has_doc,
            swatch_options
        ),
        cmd!("swatch.addUnnamed", "Add Unnamed Colors", [], None, "{} — every unnamed colour used becomes a swatch", has_doc, |s, _| {
            s.edit(|d, _| {
                let mut n = 0;
                for w in &mut d.swatches {
                    if w.hidden {
                        w.hidden = false;
                        n += 1;
                    }
                }
                Ok(json!({"added": n}))
            })
        }),
        cmd!(
            "swatch.delete",
            "Delete Swatch",
            [],
            None,
            "{name?: string, names?: [string]} — exactly one of them → {deleted}; unknown names are skipped, special swatches refuse",
            has_doc,
            |s, p| {
                let names = swatch_names_param(p)?;
                s.edit(|d, _| {
                    if names.iter().any(|name| d.swatch(name).is_some_and(|w| w.locked)) {
                        return Err(bad("swatch.delete", "special swatches can't be deleted"));
                    }
                    let before = d.swatches.len();
                    d.swatches.retain(|w| !names.contains(&w.name));
                    for name in &names {
                        d.forget_gradient_stop_swatch(name);
                    }
                    for g in &mut d.color_groups {
                        g.swatches.retain(|w| !names.contains(w));
                    }
                    Ok(json!({"deleted": before - d.swatches.len()}))
                })
            }
        ),
        cmd!(query "ink.list", "Ink Manager", [], None, "{} → {allToProcess, inks: [{name, process: bool (printed as process), alias?}]} — the spot inks", has_doc, |s, _| {
            let d = &s.doc()?.doc;
            let inks = designcraft_pdf::inks::ink_set(d);
            let inks: Vec<Value> = d
                .swatches
                .iter()
                .filter(|w| matches!(w.value, designcraft_color::swatch::SwatchValue::Color { color_type: designcraft_color::swatch::ColorType::Spot, .. }))
                .map(|w| {
                    let alias = d.inks.aliases.iter().find(|(a, _)| *a == w.name).map(|(_, t)| t.clone());
                    json!({"name": w.name, "process": designcraft_pdf::inks::spot_output(d, &inks, &w.name).1, "alias": alias})
                })
                .collect();
            Ok(json!({"allToProcess": d.inks.all_to_process, "inks": inks}))
        }),
        cmd!(
            "ink.options",
            "Ink Manager",
            [],
            None,
            "{allToProcess?: bool, ink?: spot swatch, toProcess?: bool, alias?: spot swatch | null} — output: spots to process, ink aliases",
            has_doc,
            |s, p| {
                let all = p.get("allToProcess").and_then(Value::as_bool);
                let ink = str_param(p, "ink").map(str::to_string);
                let to_process = p.get("toProcess").and_then(Value::as_bool);
                let alias = p.get("alias").cloned();
                s.edit(|d, _| {
                    if let Some(v) = all {
                        d.inks.all_to_process = v;
                    }
                    if let Some(name) = &ink {
                        let is_spot = |n: &str| {
                            d.swatch(n).is_some_and(|w| {
                                matches!(
                                    w.value,
                                    designcraft_color::swatch::SwatchValue::Color { color_type: designcraft_color::swatch::ColorType::Spot, .. }
                                )
                            })
                        };
                        if !is_spot(name) {
                            return Err(bad("ink.options", format!("`{name}` isn't a spot ink")));
                        }
                        if let Some(Value::String(to)) = &alias
                            && (!is_spot(to) || to == name)
                        {
                            return Err(bad("ink.options", format!("can't alias to `{to}`")));
                        }
                        if let Some(v) = to_process {
                            d.inks.to_process.retain(|x| x != name);
                            if v {
                                d.inks.to_process.push(name.clone());
                            }
                        }
                        match alias {
                            Some(Value::String(to)) => {
                                let mut set = designcraft_pdf::inks::ink_set(d);
                                let ids = (set.lookup(name), set.lookup(&to));
                                if let (Some(from), Some(target)) = ids
                                    && !set.alias(from, target)
                                {
                                    return Err(bad("ink.options", format!("aliasing `{name}` to `{to}` would make a loop")));
                                }
                                d.inks.aliases.retain(|(a, _)| a != name);
                                d.inks.aliases.push((name.clone(), to));
                            }
                            Some(Value::Null) => d.inks.aliases.retain(|(a, _)| a != name),
                            _ => {}
                        }
                    }
                    ok()
                })
            }
        ),
        cmd!(
            "swatch.newColorGroup",
            "New Color Group",
            [],
            None,
            "{name?, swatches?: [names]} — a Swatches panel folder (the swatches move into it) → {name}",
            has_doc,
            |s, p| {
                let names: Vec<String> = p
                    .get("swatches")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let want = str_param(p, "name").map(str::to_string);
                s.edit(|d, _| {
                    for n in &names {
                        if d.swatch(n).is_none_or(|w| w.locked) {
                            return Err(bad("swatch.newColorGroup", format!("`{n}` can't go in a group")));
                        }
                    }
                    let taken = |n: &str| d.color_groups.iter().any(|g| g.name == n);
                    let name = match want {
                        Some(n) if taken(&n) => return Err(bad("swatch.newColorGroup", format!("a group named `{n}` exists"))),
                        Some(n) => n,
                        None => (1..=d.color_groups.len() + 1)
                            .map(|i| format!("Color Group {i}"))
                            .find(|n| !taken(n))
                            .ok_or_else(|| bad("swatch.newColorGroup", "no free group name"))?,
                    };
                    for g in &mut d.color_groups {
                        g.swatches.retain(|w| !names.contains(w));
                    }
                    d.color_groups.push(designcraft_doc::ColorGroup { name: name.clone(), swatches: names });
                    Ok(json!({"name": name}))
                })
            }
        ),
        cmd!("swatch.moveToGroup", "Move to Color Group", [], None, "{swatches: [names], group: name | null (top level)}", has_doc, |s, p| {
            let names: Vec<String> = p
                .get("swatches")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let group = str_param(p, "group").map(str::to_string);
            s.edit(|d, _| {
                if let Some(g) = &group
                    && !d.color_groups.iter().any(|x| x.name == *g)
                {
                    return Err(bad("swatch.moveToGroup", format!("no color group `{g}`")));
                }
                for g in &mut d.color_groups {
                    g.swatches.retain(|w| !names.contains(w));
                }
                if let Some(g) = group.and_then(|g| d.color_groups.iter_mut().find(|x| x.name == g)) {
                    g.swatches.extend(names.iter().filter(|n| d.swatches.iter().any(|w| w.name == **n && !w.locked)).cloned());
                }
                ok()
            })
        }),
        cmd!("swatch.ungroupColorGroup", "Ungroup Color Group", [], None, "{name} — its swatches go back to the top level", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").to_string();
            s.edit(|d, _| {
                let n = d.color_groups.len();
                d.color_groups.retain(|g| g.name != name);
                if d.color_groups.len() == n {
                    return Err(bad("swatch.ungroupColorGroup", format!("no color group `{name}`")));
                }
                ok()
            })
        }),
        cmd!("swatch.renameColorGroup", "Color Group Options", [], None, "{name, to}", has_doc, |s, p| {
            let (name, to) = (str_param(p, "name").unwrap_or("").to_string(), str_param(p, "to").unwrap_or("").trim().to_string());
            s.edit(|d, _| {
                if to.is_empty() || d.color_groups.iter().any(|g| g.name == to) {
                    return Err(bad("swatch.renameColorGroup", format!("can't rename to `{to}`")));
                }
                let g = d
                    .color_groups
                    .iter_mut()
                    .find(|g| g.name == name)
                    .ok_or_else(|| bad("swatch.renameColorGroup", format!("no color group `{name}`")))?;
                g.name = to;
                ok()
            })
        }),
    ]
}

/// `swatch.delete`'s targets: `name` or `names`, exactly one of them.
fn swatch_names_param(p: &Value) -> Result<Vec<String>> {
    let give = || bad("swatch.delete", "give name or names");
    match (p.get("name"), p.get("names")) {
        (Some(name), None) => name.as_str().map(|n| vec![n.to_owned()]).ok_or_else(|| bad("swatch.delete", "names must be strings")),
        (None, Some(names)) => {
            let names = names.as_array().filter(|a| !a.is_empty()).ok_or_else(give)?;
            names.iter().map(|n| n.as_str().map(str::to_owned).ok_or_else(|| bad("swatch.delete", "names must be strings"))).collect()
        }
        _ => Err(give()),
    }
}

#[cfg(test)]
mod color_tests;

#[cfg(test)]
#[path = "text_color_tests.rs"]
mod text_color_tests;
