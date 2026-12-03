//! Only document commands explicitly reviewed here are callable. Labels, signatures and availability
//! still come from DesignCraft's live command registry, so UI and Wingman share the same contract.
use super::*;
const EDIT: &str = "anchor.create anchored.insert anchored.options anchored.release anchored.resize anchored.select article.add article.delete
article.new article.options article.remove bookmark.add bookmark.delete bookmark.rename changes.accept changes.acceptAll changes.reject
changes.rejectAll changes.track color.sample condition.apply condition.delete condition.new condition.options edit.clear
edit.duplicate edit.stepAndRepeat endnote.delete endnote.edit endnote.insert endnote.options flex.add flex.convert
flex.remove flex.reorder flex.set footnote.delete footnote.insert footnote.options footnote.setText frame.create frame.grid
gap.move guide.add guide.delete guide.deleteAll guide.liquid guide.move guide.moveBy index.addReference index.generate
index.update layer.delete layer.deleteUnused layer.duplicate layer.merge layer.move layer.new layer.others layer.set
layout.alternate.delete layout.alternate.duplicate layout.alternate.options layout.chapterNumbering layout.createGuides
layout.detachAll layout.documentSetup layout.marginsAndColumns layout.moveColumnGuide layout.numberingOptions
layout.overrideParentItems layout.pageOptions layout.pageSize layout.pages.applyParent layout.pages.delete
layout.pages.duplicateSpread layout.pages.insert layout.pages.move layout.pages.toSpread layout.parentPageSize
layout.parents.delete layout.parents.duplicate layout.parents.new layout.parents.options layout.removeOverrides
layout.section layout.spreadShuffle line.create liquid.object liquid.pageRule list.bullets list.define list.delete
list.numbers math.insert note.convertFromText note.convertToText note.delete note.edit note.new note.split object.align
object.altText object.arrange object.attributes object.bevel object.bringForward object.bringToFront
object.clearFittingOptions object.clippingPath object.clippingPathOptions object.color object.content object.convertShape
object.cornerOptions object.defaultFillStroke object.directionalFeather object.distribute object.dropShadow object.effects
object.exportOptions object.feather object.fill object.fit object.fittingOptions object.globalLight object.gradient
object.gradientFeather object.group object.hide object.innerGlow object.innerShadow object.label object.layerOptions
object.lock object.makeCompoundPath object.matchAttributes object.opacity object.outerGlow object.pathfinder
object.primaryTextFrame object.qrCode object.releaseCompoundPath object.rename object.reorder object.satin
object.sendBackward object.sendToBack object.setFlags object.setLayer object.showAll object.stroke object.swapFillStroke
object.textFrameOptions object.textWrap object.transparencyGroup object.ungroup object.unlockAll page.transition
path.addAnchor path.appendAnchor path.close path.convertAnchor path.convertPoints path.create path.deleteAnchor
path.deletePoints path.erase path.join path.moveAnchors path.reverse path.setAnchor path.smooth path.split place.drop
selection.set spelling.change states.create states.release states.rename states.show story.options story.replaceRange
story.setDirection story.setText story.unlink strokeStyle.delete strokeStyle.new style.breakLink style.cell.apply
style.cell.create style.cell.edit style.character.apply style.character.create style.character.delete style.character.edit
style.character.redefine style.compositeFont.set style.exportTag style.group style.object.apply style.object.clearOverrides
style.object.create style.object.edit style.paragraph.apply style.paragraph.create style.paragraph.delete
style.paragraph.edit style.paragraph.redefine style.table.apply style.table.create style.table.edit swatch.addColorTheme
swatch.addToSwatches swatch.addUnnamed swatch.create swatch.delete swatch.moveToGroup swatch.new swatch.newColorGroup
swatch.options swatch.renameColorGroup swatch.ungroupColorGroup table.convertFromText table.convertRowsToBody
table.convertRowsToFooter table.convertRowsToHeader table.convertToText table.delete table.deleteColumn table.deleteRow
table.distributeColumns table.distributeRows table.dropCells table.insert table.insertColumn table.insertColumnLeft
table.insertColumnRight table.insertRow table.insertRowAbove table.insertRowBelow table.merge table.moveColumn table.moveRow
table.options table.resizeBorder table.setCell table.setColumnWidth table.setRowHeight table.sortRows
table.splitHorizontally table.splitVertically table.textCell table.unmerge text.delete text.deleteSurrounding text.insert
text.release text.removeFromThread text.select text.thread text.unthread toc.generate toc.update transform.again
transform.clear transform.flip transform.move transform.resize transform.rotate transform.scale transform.set
transform.shear type.align type.alignCenter type.alignLeft type.alignRight type.allCaps type.autoTateChuYoko type.bold
type.changeCase type.char type.createOutlines type.feature type.fillWithPlaceholder type.gridSettings type.italic
type.justify type.justifyAll type.kenten type.kernPair type.kernStep type.onPath type.openType type.para type.pathOptions
type.pickUpFormat type.romanWordBreak type.rotateRoman type.ruby type.shatai type.sizeDown type.sizeUp type.storyDirection
type.swapFillStroke type.tabs.add type.tabs.change type.tabs.clear type.tabs.move type.tabs.remove type.tabs.repeat
type.tateChuYoko type.underline type.warichu variables.convertAllToText variables.convertToText variables.define
variables.delete variables.insert xref.defineFormat xref.insert xref.setFormat";
const READ: &str = "anchor.list anchored.list article.list bookmark.list changes.list color.convert condition.list document.history endnote.list
find.find footnote.list guide.list index.list note.list object.findByLabel page.transitions spelling.check states.list
strokeStyle.list style.list table.get table.getCellDiagonal table.getCellStroke toc.entries transform.info
type.openTypeFeatures type.selectionAttrs type.tabs.get variables.list xref.formats xref.list";
fn permits(id: &str, write: bool) -> bool {
    (if write { EDIT } else { READ }).split_ascii_whitespace().any(|key| key == id)
}
pub(super) fn browse(app: &DesignApp, args: &Value) -> Value {
    let q = args["query"].as_str().unwrap_or_default().to_lowercase();
    let offset = args["offset"].as_u64().unwrap_or_default() as usize;
    let mut matches = designcraft_engine::cmd::command_specs()
        .iter()
        .filter(|c| (permits(c.id, true) || permits(c.id, false)) && (c.id.to_lowercase().contains(&q) || c.label.to_lowercase().contains(&q)));
    let total = matches.clone().count();
    let rows = matches
        .by_ref()
        .skip(offset)
        .take(12)
        .map(|c| {
            let disabled = (c.enabled)(&app.session).err();
            json!({"id":c.id,"label":c.label,"menu":c.menu,"arguments":c.params,"writes":permits(c.id,true),"selectionHint":disabled})
        })
        .collect::<Vec<_>>();
    json!({"operations":rows,"total":total,"next":(offset.saturating_add(rows.len())<total).then_some(offset.saturating_add(rows.len()))})
}
pub(super) fn run(app: &mut DesignApp, write: bool, args: &Value) -> Result<Value, String> {
    let id = args["id"].as_str().ok_or("Expected a command ID from find_design_command")?;
    if !permits(id, write) {
        return Err("Not an available command in this access mode".into());
    }
    let params = &args["parameters"];
    if !params.is_object() || params.to_string().len() > 65536 {
        return Err("Expected a parameters object up to 64 KiB".into());
    }
    let s = app.session.active().ok_or("No design document")?;
    if app.ui.dialog.is_some() || s.interaction.is_some() {
        return Err("Finish the current dialog or gesture first".into());
    }
    if params
        .get("ids")
        .is_some_and(|v| !v.as_array().is_some_and(|a| a.len() <= 256 && (id == "selection.set" || !a.is_empty()) && a.iter().all(Value::is_u64)))
    {
        return Err("ids must be an array of explicit numeric object IDs".into());
    }
    if params.get("id").is_some_and(|v| !v.is_u64()) && designcraft_engine::find_command(id).is_some_and(|c| c.params.contains("ids?")) {
        return Err("An explicit object id must be a nonnegative integer".into());
    }
    if id == "edit.clear" && params.get("id").is_some() {
        return Err("Use ids for explicit deletion targets".into());
    }
    designcraft_engine::cmd::params::check_params(id, params).map_err(|e| e.to_string())?;
    if matches!(id, "anchored.resize" | "anchored.options" | "anchored.release")
        && (params.get("story").is_some() || params.get("index").is_some())
        && (!params["story"].is_u64() || !params["index"].is_u64())
    {
        return Err("Give both story and index as nonnegative integers, or omit both to use the selection".into());
    }
    if matches!(id, "story.setText" | "story.replaceRange" | "footnote.setText" | "endnote.edit" | "text.insert") && !params["text"].is_string() {
        return Err(format!("{id} requires an explicit text string"));
    }
    if id == "story.replaceRange" && (!params["start"].is_u64() || params.get("end").is_some_and(|end| !end.is_u64())) {
        return Err("Supply a nonnegative UTF-8 byte offset for start and, if present, end".into());
    }
    if let Some(n) = params.get("count")
        && matches!(id, "layout.pages.insert" | "edit.stepAndRepeat")
        && !n.as_u64().is_some_and(|x| (1..=128).contains(&x))
    {
        return Err("Use count 1–128 per operation".into());
    }
    if id == "layout.marginsAndColumns"
        && params.get("pages").is_some_and(|v| !v.as_array().is_some_and(|a| !a.is_empty() && a.len() <= 256 && a.iter().all(Value::is_u64)))
    {
        return Err("pages must be a nonempty array of page indices".into());
    }
    if id == "place.drop" {
        if let Some(v) = params.get("frame") {
            let frame = v.as_u64().and_then(|n| s.doc.item(designcraft_doc::ItemId(n))).ok_or("Expected an existing frame ID")?;
            if !frame.path.encloses_area()
                || !frame.takes_graphic()
                || frame.hidden
                || frame.locked
                || s.doc.layers.iter().any(|l| l.id == frame.layer && (l.locked || !l.visible))
            {
                return Err("Choose an unlocked graphic frame on a visible, editable layer".into());
            }
            if ["x", "y", "rect", "spread"].iter().any(|k| params.get(*k).is_some()) {
                return Err("Choose a frame or a placement position, not both".into());
            }
        } else {
            if ["x", "y"].iter().any(|k| params.get(*k).is_some_and(|v| !v.as_f64().is_some_and(f64::is_finite))) {
                return Err("Placement coordinates must be finite numbers".into());
            }
            if let Some(v) = params.get("rect") {
                let a = v
                    .as_array()
                    .filter(|a| a.len() == 4 && a.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)))
                    .ok_or("Expected four finite rectangle coordinates")?;
                let t = designcraft_tools::PLACE_DRAG_MIN;
                if a[2].as_f64().unwrap() - a[0].as_f64().unwrap() <= t || a[3].as_f64().unwrap() - a[1].as_f64().unwrap() <= t {
                    return Err("Rectangle is below the placement drag threshold".into());
                }
            } else if params.get("x").is_none() || params.get("y").is_none() {
                return Err("Supply both coordinates, a graphic frame or a placement rectangle".into());
            }
        }
    }
    let result = app.session.execute(id, params).map_err(|e| e.to_string());
    app.after_engine();
    result
}

#[cfg(test)]
#[test]
fn wingman_index_matches_native_command_access() {
    use std::collections::BTreeSet;
    let expected: BTreeSet<_> =
        [("Read", READ), ("Edit", EDIT)].into_iter().flat_map(|(access, ids)| ids.split_whitespace().map(move |id| (access, id))).collect();
    let index = include_str!("../../../../docs/wingman-commands.md");
    let documented: BTreeSet<_> = index
        .lines()
        .filter_map(|line| {
            let mut columns = line.strip_prefix("| ")?.strip_suffix(" |")?.split(" | ");
            let access = columns.next()?;
            if !matches!(access, "Read" | "Edit") {
                return None;
            }
            let ids = columns.nth(1)?;
            Some(ids.split(", ").map(move |id| (access, id.trim_matches('`'))))
        })
        .flatten()
        .collect();
    assert_eq!(expected, documented, "update documented native command IDs and access together");
}
