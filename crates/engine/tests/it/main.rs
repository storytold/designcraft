#[cfg(not(target_arch = "wasm32"))]
mod book_export;
#[cfg(not(target_arch = "wasm32"))]
mod book_preflight;
#[cfg(not(target_arch = "wasm32"))]
mod book_safety;
mod booklet;
#[cfg(target_arch = "wasm32")]
mod browser_print;
mod button_commands;
mod button_preview;
mod caret_line_end;
mod character_style_from_selection;
mod close_retention;
#[cfg(not(target_arch = "wasm32"))]
mod collection_state_atomicity;
#[cfg(not(target_arch = "wasm32"))]
mod color_policies;
#[cfg(not(target_arch = "wasm32"))]
mod color_profiles;
mod combined_close_glyph;
#[cfg(not(target_arch = "wasm32"))]
mod compose_using;
#[cfg(not(target_arch = "wasm32"))]
mod distribute_locks;
mod export_page_input;
mod find_codes;
mod find_footnotes;
mod find_objects;
mod find_scope;
mod find_tables;
#[cfg(not(target_arch = "wasm32"))]
mod hidden_spreads;
mod hyperlink_cell_text;
#[cfg(not(target_arch = "wasm32"))]
mod idml_export_over_original;
mod image_color_settings;
mod insert_pages_bounds;
mod insert_pages_parent;
#[cfg(not(target_arch = "wasm32"))]
mod layer_delete_unused;
#[cfg(not(target_arch = "wasm32"))]
mod layer_merge_descendants;
mod list_deletes;
#[cfg(not(target_arch = "wasm32"))]
mod output_settings;
mod page_owners;
mod param_keys;
mod paste_levels;
mod pdf_backend;
#[cfg(not(target_arch = "wasm32"))]
mod pdf_flatten_print_regressions;
mod preflight_panel;
mod preflight_profiles;
mod preflight_resolution;
mod presets;
mod primary_frame_columns;
mod print_summary;
mod removed_words;
mod resolve_destination;
#[cfg(not(target_arch = "wasm32"))]
mod save_readability;
#[cfg(not(target_arch = "wasm32"))]
mod save_state_atomicity;
#[cfg(not(target_arch = "wasm32"))]
mod scripting_guide;
mod separation_marks;
mod spread_shuffle;
mod story_marks;
mod stroke_tint_range;
mod structure;
mod style_delete;
mod style_groups;
mod style_load_save;
mod table_layout;
mod table_rows_columns;
mod table_style_apply;
mod table_style_clear;
mod table_style_levels;
mod table_style_load;
mod table_styles;
mod text_decorations;
mod text_frame_options_enabled;
mod text_insert_memory;
mod text_move_markers;
mod text_thread_regressions;
mod thread_color_safety;
mod trapping;
mod trapping_assign;

#[cfg(not(target_arch = "wasm32"))]
mod save_conflict;
