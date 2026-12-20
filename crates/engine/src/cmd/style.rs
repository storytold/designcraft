//! Paragraph / character styles and swatches.

use designcraft_color::{Swatch, SwatchValue};
use designcraft_doc::{CharAttrs, CharacterStyle, Effects, Item, ObjectStyle, ParaAttrs, ParagraphStyle, Styles};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc, has_text_or_frames, has_text_or_selection, ok, str_param};
use crate::{Result, Session};

mod color;
mod object;
mod paragraph;
mod shortcut;
mod swatches;

use color::{apply_color, apply_gradient, sample_color};
use object::{apply_object, clear_object_overrides, create_object, delete_object, duplicate_object, edit_object};
use paragraph::{
    apply_char, apply_para, create_char, create_para, delete_char, delete_para, edit_char, edit_para, export_tag_key, group_styles, redefine,
};
pub(crate) use paragraph::{apply_char_style, apply_para_style, check_grep_styles, grep_style_warnings};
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
            "{name, basedOn?, nextStyle?, para?: {paragraph attributes, as type.para names them: align, leftIndent, firstLineIndent, spaceBefore, spaceAfter, ignoreOpticalMargin, …; startAt?: null = continue numbering; grepStyles?: [{style, pattern}]: a pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another paragraph or character style holds, Cmd and Ctrl counting as one; \"\" clears)}",
            has_doc,
            create_para
        ),
        cmd!(
            "style.paragraph.edit",
            "Paragraph Style Options…",
            [],
            None,
            "{name, rename?, basedOn?, nextStyle?: style | null ([Same style]), resetToBase?: bool (Reset To Base: the style sets nothing of its own; `para`/`chars` then apply over its Based On), para?: {paragraph attributes, as type.para names them: align, leftIndent, spaceBefore, ignoreOpticalMargin, …; ruleAbove?/ruleBelow?: only the named rule fields change; startAt?: null = continue numbering; kinsoku?: set | null (default rules); a grepStyles pattern that can't compile is an error}, chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another paragraph or character style holds, Cmd and Ctrl counting as one; \"\" clears)}",
            has_doc,
            edit_para
        ),
        cmd!("style.paragraph.delete", "Delete Paragraph Style", [], None, "{name, replaceWith?}", has_doc, delete_para),
        cmd!(
            "style.character.create",
            "New Character Style…",
            [],
            None,
            "{name, basedOn?: style | \"[None]\", chars?: {character attributes, as type.char names them: fontFamily, fontStyle, size, leading, tracking, fill, …}, fromSelection?: bool (default false), shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another paragraph or character style holds, Cmd and Ctrl counting as one; \"\" clears)} — if true, capture the first selected character's style/local overrides (caret: typing format), then overlay chars (null unsets); only explicit fill names are validated; paragraph formatting stays inherited; no text target: chars only → {name} (made unique)",
            has_doc,
            create_char
        ),
        cmd!(
            "style.character.edit",
            "Character Style Options…",
            [],
            None,
            "{name, rename?, basedOn?: style | \"[None]\" | null, chars?: {character attribute (as type.char names them: fontFamily, fontStyle, size, …): value | null (no longer set)}, shortcut?: chord text such as \"Cmd+Alt+1\" (Cmd is Ctrl off macOS; needs Cmd or Ctrl, or a function key; a chord that edits text, such as Ctrl+K or Cmd+Left, is refused; a key the keymap can't read is refused, and so is a chord another paragraph or character style holds, Cmd and Ctrl counting as one; \"\" clears)} — renaming updates every use",
            has_doc,
            edit_char
        ),
        cmd!("style.character.delete", "Delete Character Style", [], None, "{name, replaceWith?}", has_doc, delete_char),
        cmd!(query "style.list", "List Styles", [], None, "{} → {paragraph, character, object, cell, table: style names; shortcuts: {paragraph, character: {style name: chord}}}", has_doc, |s, _| {
            let st = s.doc()?;
            let shortcuts = |styles: Vec<(&String, &String)>| -> serde_json::Map<String, Value> {
                styles.into_iter().filter(|(_, sc)| !sc.is_empty()).map(|(n, sc)| (n.clone(), json!(sc))).collect()
            };
            Ok(json!({
                "shortcuts": {
                    "paragraph": shortcuts(st.doc.styles.paragraph.iter().map(|p| (&p.name, &p.shortcut)).collect()),
                    "character": shortcuts(st.doc.styles.character.iter().map(|c| (&c.name, &c.shortcut)).collect()),
                },
                "paragraph": st.doc.styles.paragraph.iter().map(|p| &p.name).collect::<Vec<_>>(),
                "character": st.doc.styles.character.iter().map(|p| &p.name).collect::<Vec<_>>(),
                "object": st.doc.styles.object.iter().map(|p| &p.name).collect::<Vec<_>>(),
                "cell": st.doc.styles.cell.iter().map(|p| &p.name).collect::<Vec<_>>(),
                "table": st.doc.styles.table.iter().map(|p| &p.name).collect::<Vec<_>>(),
            }))
        }),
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
            "{name, replaceWith?: an object style (default [None]: items keep their look and have no style; otherwise they take the style's settings)} — built-in styles (names in [brackets]) can't be deleted; styles based on it take its own base style; a default frame style naming it falls back to the replacement (or the built-in default for [None]) → {name, replacedWith, restyled}",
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
            "{kind?: linear|radial, stops?: [{location: 0–100, color: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, …}(0..1) | swatch: a color swatch's name (as dropped on the Gradient panel: its color on screen, its inks in print), opacity?: 0–100, midpoint?: 13–87}], reverse?: bool, angle?: degrees, from?: [x,y], to?: [x,y] (spread coords: the Gradient Swatch tool's drag), target?: fill|stroke, ids?} → {swatch, kind, stops: [{location, color, swatch?, opacity, midpoint}]} — edits the fill's (or the stroke's) gradient (an unnamed gradient unless it equals a gradient swatch)",
            super::has_selection,
            apply_gradient
        ),
        cmd!(
            "style.group",
            "Move to Group",
            [],
            None,
            "{kind: paragraph|character, names: [style names], group: \"Heads\" | \"Heads/Display\" | \"\" (out of any group)} — styles are named Group/Name; every use is renamed → {renamed: {old: new}}",
            has_doc,
            group_styles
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
            "{color: \"#rrggbb\"|{c,m,y,k}(0..100)|[r,g,b](0..255)|{model: rgb|cmyk|gray, r,g,b|c,m,y,k|k}(0..1), target?: fill|stroke, text?: bool, ids?} — an unnamed colour (not in the Swatches panel until Add to Swatches) on the selection (with nothing selected, the colour of new shapes); `text`: on the selected text, or the text of the selected frames (Formatting Affects Text)",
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
        cmd!("swatch.delete", "Delete Swatch", [], None, "{name}", has_doc, |s, p| {
            let name = str_param(p, "name").unwrap_or("").to_string();
            s.edit(|d, _| {
                if d.swatch(&name).is_some_and(|w| w.locked) {
                    return Err(bad("swatch.delete", "special swatches can't be deleted"));
                }
                if d.swatch(&name).is_some_and(is_spot_swatch) && !designcraft_doc::is_process_ink(&name) {
                    d.inks.inks.retain(|s| s.name != name);
                }
                d.swatches.retain(|w| w.name != name);
                d.forget_gradient_stop_swatch(&name);
                for g in &mut d.color_groups {
                    g.swatches.retain(|w| *w != name);
                }
                ok()
            })
        }),
        cmd!(
            query "ink.list",
            "Ink Manager",
            [],
            None,
            "{} → {allToProcess, inks: [{name, kind: process|spot|other, spot: bool, print: bool, neutralDensity: number|null, defaultNeutralDensity: number|null, plate: ink|null (null: prints as process), process: bool (prints as process), alias?, toProcess: bool, duplicates: [{name, reason: sameName|sameColor}], moreDuplicates: number}]} — every ink: the process inks, the spot swatches in Swatches panel order, then other inks with settings (a placed graphic's spot inks); `duplicates`: spot inks printing the same ink on plates of their own, at most 8, with `moreDuplicates` counting the rest",
            has_doc,
            |s, _| Ok(ink_list_json(&s.doc()?.doc))
        ),
        cmd!(
            "ink.options",
            "Ink Manager",
            [],
            None,
            "{allToProcess?: bool, ink?: name, print?: bool, neutralDensity?: number|null, toProcess?: bool, alias?: spot swatch|null, inks?: [{ink, print?, neutralDensity?, toProcess?, alias?}]} — output settings per ink, as one undo step: `print` (the Ink Manager's print setting: whether separated output, which doesn't exist yet, makes the ink's plate; composite PDF and Separations Preview still show it) and `neutralDensity` (0.001–10, three decimals; null: the default) for a process ink (any case), a spot swatch or another colorant name of 1–127 bytes; `toProcess` and `alias` (Ink Alias) for a spot swatch. `ink` or `inks`, not both; nothing changes when any entry is refused",
            has_doc,
            ink_options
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

fn is_spot_swatch(w: &Swatch) -> bool {
    matches!(w.value, SwatchValue::Color { color_type: designcraft_color::swatch::ColorType::Spot, .. })
}

fn ink_list_json(d: &designcraft_doc::Document) -> Value {
    use designcraft_pdf::inks::{DuplicateReason, InkKind};
    let inks: Vec<Value> = designcraft_pdf::inks::ink_list(d)
        .into_iter()
        .map(|i| {
            let kind = match i.kind {
                InkKind::Process(_) => "process",
                InkKind::Spot => "spot",
                InkKind::Other => "other",
            };
            let duplicates: Vec<Value> = i
                .duplicates
                .iter()
                .map(|x| {
                    let reason = match x.reason {
                        DuplicateReason::SameName => "sameName",
                        DuplicateReason::SameColor => "sameColor",
                    };
                    json!({"name": x.name, "reason": reason})
                })
                .collect();
            let mut v = json!({
                "name": i.name,
                "kind": kind,
                "spot": !matches!(i.kind, InkKind::Process(_)),
                "print": i.print,
                "neutralDensity": i.neutral_density.map(density_json),
                "defaultNeutralDensity": i.default_neutral_density.map(density_json),
                "process": i.plate.is_none() || matches!(i.kind, InkKind::Process(_)),
                "plate": i.plate,
                "toProcess": i.to_process,
                "duplicates": duplicates,
                "moreDuplicates": i.more_duplicates,
            });
            if let (Some(alias), Some(o)) = (i.alias, v.as_object_mut()) {
                o.insert("alias".into(), json!(alias));
            }
            v
        })
        .collect();
    json!({"allToProcess": d.inks.all_to_process, "inks": inks})
}

/// A neutral density as JSON: its three decimals, without the noise of widening the `f32`.
fn density_json(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

/// One ink's changes in an `ink.options` call. `None` leaves a setting as it is.
struct InkChange {
    ink: String,
    print: Option<bool>,
    /// `Some(None)`: back to the default.
    neutral_density: Option<Option<f32>>,
    to_process: Option<bool>,
    /// `Some(None)`: no alias.
    alias: Option<Option<String>>,
}

/// Reads one `ink.options` entry (`p` itself, or an element of `inks`), checking each value's
/// type and range; names are checked against the document when the change is made.
fn ink_change(p: &Value) -> Result<InkChange> {
    let err = |m: String| bad("ink.options", m);
    let ink = match p.get("ink") {
        Some(Value::String(n)) => n.clone(),
        Some(v) => return Err(err(format!("`{v}` isn't an ink name"))),
        None => return Err(err("each entry of `inks` needs `ink`".into())),
    };
    let flag = |key: &str| match p.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(err(format!("`{key}`: true or false"))),
    };
    let neutral_density = match p.get("neutralDensity") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => {
            let d = v.as_f64().and_then(craft_prepress::checked_neutral_density);
            Some(Some(d.ok_or_else(|| err("`neutralDensity`: 0.001–10, or null for the default".into()))?))
        }
    };
    let alias = match p.get("alias") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(to)) => Some(Some(to.clone())),
        Some(v) => return Err(err(format!("can't alias to `{v}`"))),
    };
    Ok(InkChange { ink, print: flag("print")?, neutral_density, to_process: flag("toProcess")?, alias })
}

/// Whether `name` can carry print and density settings: a process ink in any case, a spot
/// swatch, or another colorant name a PDF can hold (1–127 bytes, not `All` or `None`).
fn is_ink_name(d: &designcraft_doc::Document, name: &str) -> bool {
    designcraft_doc::process_ink_name(name).is_some()
        || d.swatch(name).is_some_and(is_spot_swatch)
        || ((1..=127).contains(&name.len()) && name != "All" && name != "None")
}

/// Applies one checked entry to `d`. An error leaves `d` half changed; the caller's
/// `Session::edit` discards it.
fn apply_ink_change(d: &mut designcraft_doc::Document, c: InkChange) -> Result<()> {
    // A name output reads as a process ink (`/Cyan`, `/C#79an`) is that process ink, as is a
    // process name in another case unless a spot swatch has that name.
    let decoded = craft_prepress::normalize_name(&c.ink).into_owned();
    let name = if designcraft_doc::is_process_ink(&decoded) {
        decoded
    } else {
        match designcraft_doc::process_ink_name(&c.ink) {
            Some(p) if !d.swatch(&c.ink).is_some_and(is_spot_swatch) => p.to_string(),
            _ => c.ink,
        }
    };
    if c.to_process.is_some() || c.alias.is_some() {
        if !d.swatch(&name).is_some_and(is_spot_swatch) {
            return Err(bad("ink.options", format!("`{name}` isn't a spot ink")));
        }
    } else if !is_ink_name(d, &name) {
        return Err(bad("ink.options", format!("`{name}` isn't an ink name")));
    }
    if c.print.is_some() || c.neutral_density.is_some() {
        d.inks.set(&name, |s| {
            if let Some(v) = c.print {
                s.print = v;
            }
            if let Some(v) = c.neutral_density {
                s.neutral_density = v;
            }
        });
    }
    if let Some(v) = c.to_process {
        d.inks.to_process.retain(|x| *x != name);
        if v {
            d.inks.to_process.push(name.clone());
        }
    }
    match c.alias {
        Some(Some(to)) => {
            if !d.swatch(&to).is_some_and(is_spot_swatch) || to == name {
                return Err(bad("ink.options", format!("can't alias to `{to}`")));
            }
            let mut set = designcraft_pdf::inks::ink_set(d);
            if let (Some(from), Some(target)) = (set.lookup(&name), set.lookup(&to))
                && !set.alias(from, target)
            {
                return Err(bad("ink.options", format!("aliasing `{name}` to `{to}` would make a loop")));
            }
            d.inks.aliases.retain(|(a, _)| *a != name);
            d.inks.aliases.push((name, to));
        }
        Some(None) => d.inks.aliases.retain(|(a, _)| *a != name),
        None => {}
    }
    Ok(())
}

fn ink_options(s: &mut Session, p: &Value) -> Result<Value> {
    let all = match p.get("allToProcess") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad("ink.options", "`allToProcess`: true or false")),
    };
    if p.get("ink").is_none() && ["print", "neutralDensity", "toProcess", "alias"].iter().any(|k| p.get(*k).is_some()) {
        return Err(bad("ink.options", "`print`, `neutralDensity`, `toProcess` and `alias` need `ink`, or go in each entry of `inks`"));
    }
    let changes = match (p.get("ink"), p.get("inks")) {
        (Some(_), Some(_)) => return Err(bad("ink.options", "give `ink` or `inks`, not both")),
        (Some(_), None) => vec![ink_change(p)?],
        (None, Some(Value::Array(entries))) => entries.iter().map(ink_change).collect::<Result<Vec<_>>>()?,
        (None, Some(_)) => return Err(bad("ink.options", "`inks`: a list of {ink, …} entries")),
        (None, None) => Vec::new(),
    };
    s.edit(|d, _| {
        if let Some(v) = all {
            d.inks.all_to_process = v;
        }
        for c in changes {
            apply_ink_change(d, c)?;
        }
        ok()
    })
}

#[cfg(test)]
mod color_tests;

#[cfg(test)]
mod ink_options_tests;

#[cfg(test)]
#[path = "text_color_tests.rs"]
mod text_color_tests;
