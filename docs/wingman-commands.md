# Wingman command index — DesignCraft

[Guide](wingman.md) · [Command index](wingman-commands.md) · [Capability map](wingman-parity.md)

Search by a menu label or command ID. Inspect availability and arguments for the current document and selection before applying the edit. The catalog below names the model-facing functions; the active section and access mode determine which ones are offered on a turn.

## Design tools

| Tool | Use |
| --- | --- |
| `find_design_command` | Read · Search by native command ID or menu label (e.g. path, gradient, table, style, layout). Returns current availability, parameter contract and access mode. |
| `read_design_command` | Read · Inspect a read command returned by find_design_command with its documented parameters. |
| `edit_design_command` | Edit · Execute one document operation returned by find_design_command with its documented parameters. Uses native selection, validation and history. |

## Text

| Tool | Use |
| --- | --- |
| `format_text` | Edit · Format the native text range or selected text frames. Size is points; tracking is thousandths of an em. |
| `read_story` | Read · Read a slice of a frame’s linked text story. The start and returned next offset are UTF-8 bytes; limit counts characters. |
| `select_text` | Edit · Select a range by UTF-8 byte offsets in a story. These match the byte offsets from read_story. |
| `align_paragraph` | Edit · Set paragraph alignment in the text selection or selected text frames. |
| `insert_text` | Edit · Type at the native text caret or replace its selected text. |

## Color

| Tool | Use |
| --- | --- |
| `stroke_frames` | Edit · Set the outline of selected frames in document points. |
| `define_swatch` | Edit · Create a named color swatch from a hex RGB color. |
| `fill_frames` | Edit · Apply a named swatch to selected frames, optionally setting a tint (0 to 1). |

## Document

| Tool | Use |
| --- | --- |
| `inspect_context` | Read · Read the active document, selection, layers or named swatches before editing. |

## Layout

| Tool | Use |
| --- | --- |
| `list_frames` | Read · List page items from one spread (zero-based) or the children of a group, with frame, layer and story IDs. |
| `rotate_frames` | Edit · Rotate selected objects by degrees counterclockwise around their center. |
| `resize_frames` | Edit · Map the selected objects from a source bounds rectangle to a target rectangle [x0,y0,x1,y1], optionally scaling their content. |
| `select_frames` | Edit · Select exact layout item IDs in the document. |
| `create_frame` | Edit · Create a frame at spread coordinates [left,top,right,bottom] in points. Text frames may include text. |
| `move_frames` | Edit · Move selected frames by a delta in points. |
| `insert_pages` | Edit · Insert pages after a zero-based page index; omit after to append. |

## Arrange

| Tool | Use |
| --- | --- |
| `bring_to_front` | Edit · Bring selected items to front. |
| `send_to_back` | Edit · Send selected items to back. |
| `group_frames` | Edit · Group selected objects. |
| `ungroup_frames` | Edit · Ungroup selected objects. |

## Layers

| Tool | Use |
| --- | --- |
| `create_layer` | Edit · Add a named document layer. |

## Native command IDs

Use the discovery tool above for the argument names, units and availability of a specific ID. These IDs are arguments to a tool, not independently advertised functions.

| Access | Group | IDs |
| --- | --- | --- |
| Read | anchor | `anchor.list` |
| Read | anchored | `anchored.list` |
| Read | article | `article.list` |
| Read | bookmark | `bookmark.list` |
| Read | changes | `changes.list` |
| Read | color | `color.convert` |
| Read | condition | `condition.list` |
| Read | document | `document.history` |
| Read | endnote | `endnote.list` |
| Read | find | `find.find` |
| Read | footnote | `footnote.list` |
| Read | guide | `guide.list` |
| Read | index | `index.list` |
| Read | note | `note.list` |
| Read | object | `object.findByLabel` |
| Read | page | `page.transitions` |
| Read | spelling | `spelling.check` |
| Read | states | `states.list` |
| Read | strokeStyle | `strokeStyle.list` |
| Read | style | `style.list` |
| Read | table | `table.get`, `table.getCellDiagonal`, `table.getCellStroke` |
| Read | toc | `toc.entries` |
| Read | transform | `transform.info` |
| Read | type | `type.openTypeFeatures`, `type.selectionAttrs`, `type.tabs.get` |
| Read | variables | `variables.list` |
| Read | xref | `xref.formats`, `xref.list` |
| Edit | anchor | `anchor.create` |
| Edit | anchored | `anchored.insert`, `anchored.options`, `anchored.release`, `anchored.resize`, `anchored.select` |
| Edit | article | `article.add`, `article.delete`, `article.new`, `article.options`, `article.remove` |
| Edit | bookmark | `bookmark.add`, `bookmark.delete`, `bookmark.rename` |
| Edit | changes | `changes.accept`, `changes.acceptAll`, `changes.reject`, `changes.rejectAll`, `changes.track` |
| Edit | color | `color.sample` |
| Edit | condition | `condition.apply`, `condition.delete`, `condition.new`, `condition.options` |
| Edit | edit | `edit.clear`, `edit.duplicate`, `edit.stepAndRepeat` |
| Edit | endnote | `endnote.delete`, `endnote.edit`, `endnote.insert`, `endnote.options` |
| Edit | flex | `flex.add`, `flex.convert`, `flex.remove`, `flex.reorder`, `flex.set` |
| Edit | footnote | `footnote.delete`, `footnote.insert`, `footnote.options`, `footnote.setText` |
| Edit | frame | `frame.create`, `frame.grid` |
| Edit | gap | `gap.move` |
| Edit | guide | `guide.add`, `guide.delete`, `guide.deleteAll`, `guide.liquid`, `guide.move`, `guide.moveBy` |
| Edit | index | `index.addReference`, `index.generate`, `index.update` |
| Edit | layer | `layer.delete`, `layer.deleteUnused`, `layer.duplicate`, `layer.merge`, `layer.move`, `layer.new`, `layer.others`, `layer.set` |
| Edit | layout | `layout.alternate.delete`, `layout.alternate.duplicate`, `layout.alternate.options`, `layout.chapterNumbering`, `layout.createGuides`, `layout.detachAll`, `layout.documentSetup`, `layout.marginsAndColumns`, `layout.moveColumnGuide`, `layout.numberingOptions`, `layout.overrideParentItems`, `layout.pageOptions`, `layout.pageSize`, `layout.pages.applyParent`, `layout.pages.delete`, `layout.pages.duplicateSpread`, `layout.pages.insert`, `layout.pages.move`, `layout.pages.toSpread`, `layout.parentPageSize`, `layout.parents.delete`, `layout.parents.duplicate`, `layout.parents.new`, `layout.parents.options`, `layout.removeOverrides`, `layout.section`, `layout.spreadShuffle` |
| Edit | line | `line.create` |
| Edit | liquid | `liquid.object`, `liquid.pageRule` |
| Edit | list | `list.bullets`, `list.define`, `list.delete`, `list.numbers` |
| Edit | math | `math.insert` |
| Edit | note | `note.convertFromText`, `note.convertToText`, `note.delete`, `note.edit`, `note.new`, `note.split` |
| Edit | object | `object.align`, `object.altText`, `object.arrange`, `object.attributes`, `object.bevel`, `object.bringForward`, `object.bringToFront`, `object.clearFittingOptions`, `object.clippingPath`, `object.clippingPathOptions`, `object.color`, `object.content`, `object.convertShape`, `object.cornerOptions`, `object.defaultFillStroke`, `object.directionalFeather`, `object.distribute`, `object.dropShadow`, `object.effects`, `object.exportOptions`, `object.feather`, `object.fill`, `object.fit`, `object.fittingOptions`, `object.globalLight`, `object.gradient`, `object.gradientFeather`, `object.group`, `object.hide`, `object.innerGlow`, `object.innerShadow`, `object.label`, `object.layerOptions`, `object.lock`, `object.makeCompoundPath`, `object.matchAttributes`, `object.opacity`, `object.outerGlow`, `object.pathfinder`, `object.primaryTextFrame`, `object.qrCode`, `object.releaseCompoundPath`, `object.rename`, `object.reorder`, `object.satin`, `object.sendBackward`, `object.sendToBack`, `object.setFlags`, `object.setLayer`, `object.showAll`, `object.stroke`, `object.swapFillStroke`, `object.textFrameOptions`, `object.textWrap`, `object.transparencyGroup`, `object.ungroup`, `object.unlockAll` |
| Edit | page | `page.transition` |
| Edit | path | `path.addAnchor`, `path.appendAnchor`, `path.close`, `path.convertAnchor`, `path.convertPoints`, `path.create`, `path.deleteAnchor`, `path.deletePoints`, `path.erase`, `path.join`, `path.moveAnchors`, `path.reverse`, `path.setAnchor`, `path.smooth`, `path.split` |
| Edit | place | `place.drop` |
| Edit | selection | `selection.set` |
| Edit | spelling | `spelling.change` |
| Edit | states | `states.create`, `states.release`, `states.rename`, `states.show` |
| Edit | story | `story.options`, `story.replaceRange`, `story.setDirection`, `story.setText`, `story.unlink` |
| Edit | strokeStyle | `strokeStyle.delete`, `strokeStyle.new` |
| Edit | style | `style.breakLink`, `style.cell.apply`, `style.cell.create`, `style.cell.edit`, `style.character.apply`, `style.character.create`, `style.character.delete`, `style.character.edit`, `style.character.redefine`, `style.compositeFont.set`, `style.exportTag`, `style.group`, `style.object.apply`, `style.object.clearOverrides`, `style.object.create`, `style.object.edit`, `style.paragraph.apply`, `style.paragraph.create`, `style.paragraph.delete`, `style.paragraph.edit`, `style.paragraph.redefine`, `style.table.apply`, `style.table.create`, `style.table.edit` |
| Edit | swatch | `swatch.addColorTheme`, `swatch.addToSwatches`, `swatch.addUnnamed`, `swatch.create`, `swatch.delete`, `swatch.moveToGroup`, `swatch.new`, `swatch.newColorGroup`, `swatch.options`, `swatch.renameColorGroup`, `swatch.ungroupColorGroup` |
| Edit | table | `table.convertFromText`, `table.convertRowsToBody`, `table.convertRowsToFooter`, `table.convertRowsToHeader`, `table.convertToText`, `table.delete`, `table.deleteColumn`, `table.deleteRow`, `table.distributeColumns`, `table.distributeRows`, `table.dropCells`, `table.insert`, `table.insertColumn`, `table.insertColumnLeft`, `table.insertColumnRight`, `table.insertRow`, `table.insertRowAbove`, `table.insertRowBelow`, `table.merge`, `table.moveColumn`, `table.moveRow`, `table.options`, `table.resizeBorder`, `table.setCell`, `table.setColumnWidth`, `table.setRowHeight`, `table.sortRows`, `table.splitHorizontally`, `table.splitVertically`, `table.textCell`, `table.unmerge` |
| Edit | text | `text.delete`, `text.deleteSurrounding`, `text.insert`, `text.release`, `text.removeFromThread`, `text.select`, `text.thread`, `text.unthread` |
| Edit | toc | `toc.generate`, `toc.update` |
| Edit | transform | `transform.again`, `transform.clear`, `transform.flip`, `transform.move`, `transform.resize`, `transform.rotate`, `transform.scale`, `transform.set`, `transform.shear` |
| Edit | type | `type.align`, `type.alignCenter`, `type.alignLeft`, `type.alignRight`, `type.allCaps`, `type.autoTateChuYoko`, `type.bold`, `type.changeCase`, `type.char`, `type.createOutlines`, `type.feature`, `type.fillWithPlaceholder`, `type.gridSettings`, `type.italic`, `type.justify`, `type.justifyAll`, `type.kenten`, `type.kernPair`, `type.kernStep`, `type.onPath`, `type.openType`, `type.para`, `type.pathOptions`, `type.pickUpFormat`, `type.romanWordBreak`, `type.rotateRoman`, `type.ruby`, `type.shatai`, `type.sizeDown`, `type.sizeUp`, `type.storyDirection`, `type.swapFillStroke`, `type.tabs.add`, `type.tabs.change`, `type.tabs.clear`, `type.tabs.move`, `type.tabs.remove`, `type.tabs.repeat`, `type.tateChuYoko`, `type.underline`, `type.warichu` |
| Edit | variables | `variables.convertAllToText`, `variables.convertToText`, `variables.define`, `variables.delete`, `variables.insert` |
| Edit | xref | `xref.defineFormat`, `xref.insert`, `xref.setFormat` |
