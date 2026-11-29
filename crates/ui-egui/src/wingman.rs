mod catalog;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod parity;

use crate::DesignApp;
use craft_wingman::{Host, Tool};
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

#[cfg(test)]
mod tests;

fn available(app: &DesignApp) -> bool {
    app.ui.show_wingman_pane && app.ui.screen_mode != crate::ScreenMode::Presentation && app.ui.hidden_panels == 0
}

/// Reserve the trailing tile before laying out the scrollable title-bar controls.
pub(super) fn launcher(app: &mut DesignApp, ui: &mut egui::Ui, band: egui::Rect) -> egui::Rect {
    if !available(app) || band.width() < 128.0 {
        app.wingman_launcher = None;
        return band;
    }
    let tile = egui::Rect::from_min_max(egui::pos2(band.right() - 88.0, band.top()), band.max);
    let label = crate::i18n::tr(&app.ui.language, "Wingman");
    ui.scope_builder(egui::UiBuilder::new().max_rect(tile).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        let response = craft_wingman::commands::ribbon_tile(ui, &mut app.wingman_open, &label, true);
        app.wingman_launcher = Some(response.id);
        if response.clicked() && !app.wingman_open {
            app.wingman.close();
        }
    });
    egui::Rect::from_min_max(band.min, egui::pos2(tile.left() - 6.0, band.bottom()))
}

pub(super) fn close_if_unavailable(app: &mut DesignApp) {
    if app.wingman_open && !available(app) {
        app.wingman_open = false;
        app.wingman.close();
    }
}

pub(super) fn pane(app: &mut DesignApp, ui: &mut egui::Ui) {
    close_if_unavailable(app);
    if !app.wingman_open {
        return;
    }
    let max = (ui.available_width() * 0.65).max(1.0);
    let frame = egui::Frame::NONE.fill(crate::theme::Tokens::get(ui.ctx()).app_bar).inner_margin(8);
    let closed = egui::Panel::right("wingman")
        .resizable(true)
        .min_size(max.min(195.0))
        .default_size(max.min(330.0))
        .max_size(max)
        .frame(frame)
        .show(ui, |ui| {
            let mut chat = std::mem::take(&mut app.wingman);
            let closed = chat.show(ui, app);
            app.wingman = chat;
            closed
        })
        .inner;
    if closed {
        app.wingman_open = false;
        if let Some(id) = app.wingman_launcher {
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}
struct Action {
    tool: Tool,
    name: &'static str,
    command: &'static str,
    schema: Value,
}

fn action(name: &'static str, command: &'static str, section: &str, description: &str, properties: Value, required: &[&str]) -> Action {
    let schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
    Action { tool: Tool::new(name, description, schema.clone(), !command.is_empty()).section(section), name, command, schema }
}

fn arguments(name: &str, args: &Value) -> Result<Action, String> {
    let action = actions().into_iter().find(|spec| spec.name == name).ok_or("Unknown Wingman tool")?;
    let obj = args.as_object().ok_or("Expected a JSON object")?;
    for key in action.schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !obj.contains_key(key) {
            return Err(format!("Missing {key}"));
        }
    }
    for (key, value) in obj {
        let prop = action.schema["properties"].get(key).ok_or_else(|| format!("Unknown parameter {key}"))?;
        let valid = match prop["type"].as_str() {
            Some("object") => value.is_object() && value.to_string().len() <= 65536,
            Some("integer") => value.is_i64() || value.is_u64(),
            Some("number") => value.is_number(),
            Some("string") => value.as_str().is_some_and(|s| s.len() <= 65536),
            Some("boolean") => value.is_boolean(),
            Some("array") => value.as_array().is_some_and(|a| {
                a.len() >= prop["minItems"].as_u64().unwrap_or(0) as usize
                    && a.len() <= prop["maxItems"].as_u64().unwrap_or(256) as usize
                    && a.iter().all(|v| if prop["items"]["type"] == "integer" { v.is_u64() } else { v.is_number() })
            }),
            _ => false,
        };
        if !valid
            || prop["enum"].as_array().is_some_and(|values| !values.contains(value))
            || value
                .as_f64()
                .is_some_and(|v| prop["minimum"].as_f64().is_some_and(|min| v < min) || prop["maximum"].as_f64().is_some_and(|max| v > max))
        {
            return Err(format!("Invalid {key}: expected {prop}"));
        }
    }
    Ok(action)
}

fn actions() -> Vec<Action> {
    vec![
        action(
            "find_design_command",
            "",
            "Design tools",
            "Search by native command ID or menu label (e.g. path, gradient, table, style, layout). Returns current availability, parameter contract and access mode.",
            json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0}}),
            &[],
        ),
        action(
            "read_design_command",
            "",
            "Design tools",
            "Inspect a read command returned by find_design_command with its documented parameters.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "edit_design_command",
            "wingman.native",
            "Design tools",
            "Execute one document operation returned by find_design_command with its documented parameters. Uses native selection, validation and history.",
            json!({"id":{"type":"string"},"parameters":{"type":"object"}}),
            &["id", "parameters"],
        ),
        action(
            "format_text",
            "type.char",
            "Text",
            "Format the native text range or selected text frames. Size is points; tracking is thousandths of an em.",
            json!({"fontFamily":{"type":"string"},"fontStyle":{"type":"string"},"size":{"type":"number","exclusiveMinimum":0,"minimum":0.1,"maximum":2000},"tracking":{"type":"number","minimum":-1000,"maximum":10000},"underline":{"type":"boolean"}}),
            &[],
        ),
        action(
            "stroke_frames",
            "object.stroke",
            "Color",
            "Set the outline of selected frames in document points.",
            json!({"weight":{"type":"number","minimum":0,"maximum":1000},"swatch":{"type":"string"},"align":{"type":"string","enum":["inside","center","outside"]}}),
            &[],
        ),
        action(
            "inspect_context",
            "",
            "Document",
            "Read the active document, selection, layers or named swatches before editing.",
            json!({"view":{"type":"string","enum":["document","selection","layers","swatches"]}}),
            &["view"],
        ),
        action(
            "list_frames",
            "",
            "Layout",
            "List page items from one spread (zero-based) or the children of a group, with frame, layer and story IDs.",
            json!({"spread":{"type":"integer","minimum":0},"group":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":128}}),
            &[],
        ),
        action(
            "read_story",
            "",
            "Text",
            "Read a slice of a frame’s linked text story. The start and returned next offset are UTF-8 bytes; limit counts characters.",
            json!({"story":{"type":"integer","minimum":0},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":8192}}),
            &["story"],
        ),
        action(
            "define_swatch",
            "swatch.create",
            "Color",
            "Create a named color swatch from a hex RGB color.",
            json!({"name":{"type":"string"},"color":{"type":"string"}}),
            &["name", "color"],
        ),
        action(
            "fill_frames",
            "object.fill",
            "Color",
            "Apply a named swatch to selected frames, optionally setting a tint (0 to 1).",
            json!({"swatch":{"type":"string"},"tint":{"type":"number","minimum":0,"maximum":1}}),
            &["swatch"],
        ),
        action(
            "rotate_frames",
            "transform.rotate",
            "Layout",
            "Rotate selected objects by degrees counterclockwise around their center.",
            json!({"angle":{"type":"number"}}),
            &["angle"],
        ),
        action(
            "resize_frames",
            "transform.resize",
            "Layout",
            "Map the selected objects from a source bounds rectangle to a target rectangle [x0,y0,x1,y1], optionally scaling their content.",
            json!({"from":{"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4},"to":{"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4},"content":{"type":"boolean"}}),
            &["from", "to"],
        ),
        action(
            "select_text",
            "text.select",
            "Text",
            "Select a range by UTF-8 byte offsets in a story. These match the byte offsets from read_story.",
            json!({"story":{"type":"integer","minimum":0},"anchor":{"type":"integer","minimum":0},"focus":{"type":"integer","minimum":0}}),
            &["story", "anchor", "focus"],
        ),
        action(
            "select_frames",
            "selection.set",
            "Layout",
            "Select exact layout item IDs in the document.",
            json!({"ids":{"type":"array","items":{"type":"integer"},"maxItems":256}}),
            &["ids"],
        ),
        action(
            "create_frame",
            "frame.create",
            "Layout",
            "Create a frame at spread coordinates [left,top,right,bottom] in points. Text frames may include text.",
            json!({"spread":{"type":"integer","minimum":0},"rect":{"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4},"shape":{"type":"string","enum":["rectangle","ellipse","polygon"]},"content":{"type":"string","enum":["text","graphic","unassigned"]},"text":{"type":"string"},"caret":{"type":"boolean"}}),
            &["rect"],
        ),
        action(
            "move_frames",
            "transform.move",
            "Layout",
            "Move selected frames by a delta in points.",
            json!({"dx":{"type":"number"},"dy":{"type":"number"}}),
            &["dx", "dy"],
        ),
        action("bring_to_front", "object.bringToFront", "Arrange", "Bring selected items to front.", json!({}), &[]),
        action("send_to_back", "object.sendToBack", "Arrange", "Send selected items to back.", json!({}), &[]),
        action("group_frames", "object.group", "Arrange", "Group selected objects.", json!({}), &[]),
        action("ungroup_frames", "object.ungroup", "Arrange", "Ungroup selected objects.", json!({}), &[]),
        action(
            "insert_pages",
            "layout.pages.insert",
            "Layout",
            "Insert pages after a zero-based page index; omit after to append.",
            json!({"count":{"type":"integer","minimum":1,"maximum":128},"after":{"type":"integer","minimum":0}}),
            &[],
        ),
        action("create_layer", "layer.new", "Layers", "Add a named document layer.", json!({"name":{"type":"string"}}), &["name"]),
        action(
            "align_paragraph",
            "type.align",
            "Text",
            "Set paragraph alignment in the text selection or selected text frames.",
            json!({"align":{"type":"string","enum":["left","center","right"]}}),
            &["align"],
        ),
        action(
            "insert_text",
            "text.insert",
            "Text",
            "Type at the native text caret or replace its selected text.",
            json!({"text":{"type":"string"}}),
            &["text"],
        ),
    ]
}

fn frame(item: &designcraft_doc::Item) -> Value {
    let r = item.bounds();
    let story = match &item.content {
        designcraft_doc::Content::Text(t) => Some(t.story.0),
        _ => None,
    };
    json!({"id":item.id.0,"layer":item.layer.0,"name":item.name,"shape":item.shape,"bounds":[r.x0,r.y0,r.x1,r.y1],"children":item.children().len(),"story":story,"locked":item.locked})
}

impl Host for DesignApp {
    fn supports_visual(&self) -> bool {
        self.canvas_rect.is_some() && self.session.active().is_some_and(|d| !d.editing_parents)
    }
    fn visual_png(&self) -> Result<Vec<u8>, String> {
        let d = self.session.active().ok_or("No layout is open")?;
        let abs = crate::canvas::current_page(self).ok_or("No document page is in view")?;
        let page = d.doc.page(abs).ok_or("Unknown page")?;
        let extent = page.width.max(page.height);
        if !extent.is_finite() || extent <= 0.0 {
            return Err("Invalid page dimensions".into());
        }
        let mut renderer = designcraft_render::Renderer::new();
        let options = designcraft_render::RenderOptions { background: Some([255; 4]), ..Default::default() };
        let page =
            renderer.render_page(&d.doc, &self.session.cache, abs, 1024.0 / extent, false, &options).ok_or("Could not render the active page")?;
        let png = page.to_png();
        if png.is_empty() {
            return Err("Could not encode the page preview".into());
        }
        Ok(png)
    }
    fn app_name(&self) -> &'static str {
        "DesignCraft"
    }
    fn target(&self) -> String {
        self.session.active().map_or_else(
            || "home".into(),
            |d| {
                let mut h = DefaultHasher::new();
                // This gate runs while a reply is pending. Hash native IDs without formatting
                // selection JSON or rebuilding the entire spread layout on each UI pass.
                let s = &d.selection;
                s.items.hash(&mut h);
                s.anchors.hash(&mut h);
                (s.page, s.parent_page, s.key, s.content, d.editing_parents).hash(&mut h);
                s.text.as_ref().map(|t| (t.story, t.anchor, t.focus, t.frame, t.cell.map(|c| (c.table, c.row, c.col)))).hash(&mut h);
                s.cells.as_ref().map(|c| (c.story, c.table, c.range.r0, c.range.c0, c.range.r1, c.range.c1)).hash(&mut h);
                for g in &s.guides {
                    (g.spread, g.page, g.index).hash(&mut h);
                }
                self.session.loaded.as_ref().map(|l| l.asset.0).hash(&mut h);
                for next in &self.session.loaded_queue {
                    next.asset.0.hash(&mut h);
                }
                self.view().map(|v| (v.origin.x.to_bits(), v.origin.y.to_bits(), v.zoom.to_bits())).hash(&mut h);
                format!("{}:{}:{}:{}:{}", d.identity_epoch, d.uid, d.revision, d.active_layer.0, h.finish())
            },
        )
    }
    fn references(&self) -> &'static [&'static str] {
        &["document", "selection", "layers", "swatches"]
    }
    fn reference(&self, name: &str) -> Option<Value> {
        let d = self.session.active()?;
        Some(match name {
            "swatches" => {
                json!({"count":d.doc.swatches.len(),"swatches":d.doc.swatches.iter().take(128).map(|s| json!({"name":s.name,"locked":s.locked})).collect::<Vec<_>>()})
            }
            "document" => {
                json!({"title":d.doc.title,"pages":d.doc.page_count(),"spreads":d.doc.spreads.len(),"layers":d.doc.layers.len(),"revision":d.revision,"loadedGraphic":self.session.loaded.as_ref().map(|l|json!({"id":l.asset.0,"name":d.doc.assets.get(&l.asset).map(|a|&a.name),"size":l.size}))})
            }
            "selection" => {
                json!({"page":d.selection.page,"frames":d.selection.items.iter().take(80).filter_map(|id| d.doc.item(*id).map(frame)).collect::<Vec<_>>(),"count":d.selection.items.len(),"text":d.selection.text,"cells":d.selection.cells})
            }
            "layers" => {
                json!({"active":d.active_layer.0,"count":d.doc.layers.len(),"layers":d.doc.layers.iter().take(128).map(|l| json!({"id":l.id.0,"name":l.name,"locked":l.locked,"visible":l.visible})).collect::<Vec<_>>()})
            }
            _ => return None,
        })
    }
    fn tools(&self) -> Vec<Tool> {
        let has_document = self.session.active().is_some();
        actions().into_iter().filter(|a| has_document || a.name == "find_design_command").map(|s| s.tool).collect()
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let spec = arguments(name, args)?;
        match name {
            "find_design_command" => return Ok(catalog::browse(self, args)),
            "read_design_command" | "edit_design_command" => return catalog::run(self, name == "edit_design_command", args),
            _ => {}
        }
        if name == "inspect_context" {
            return self.reference(args["view"].as_str().ok_or("Expected a view name")?).ok_or_else(|| "No active document".into());
        }
        let d = self.session.active().ok_or("No layout document is open")?;
        if !spec.command.is_empty() && (self.ui.dialog.is_some() || d.interaction.is_some()) {
            return Err("Finish the current dialog or canvas gesture before editing".into());
        }
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        match name {
            "list_frames" => {
                let items = if let Some(group) = args["group"].as_u64() {
                    d.doc.item(designcraft_doc::ItemId(group)).ok_or("Unknown group")?.children()
                } else {
                    &d.doc.spreads.get(args["spread"].as_u64().unwrap_or(0) as usize).ok_or("Unknown spread")?.items
                };
                let limit = args["limit"].as_u64().unwrap_or(64) as usize;
                Ok(json!({"total":items.len(),"offset":offset,"items":items.iter().skip(offset).take(limit).map(|i| frame(i)).collect::<Vec<_>>()}))
            }
            "read_story" => {
                let story = d.doc.story(designcraft_doc::StoryId(args["story"].as_u64().ok_or("Expected story ID")?)).ok_or("Unknown story")?;
                let mut chars = story.text.get(offset..).ok_or("Offset must be a UTF-8 byte boundary inside the story")?.chars();
                let text: String = chars.by_ref().take(args["limit"].as_u64().unwrap_or(2048) as usize).collect();
                Ok(json!({"offset":offset,"next":offset+text.len(),"more":chars.next().is_some(),"text":text}))
            }
            _ => self.run(spec.command, args.clone()),
        }
    }
}
