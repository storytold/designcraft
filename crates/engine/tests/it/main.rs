#[cfg(not(target_arch = "wasm32"))]
mod book_export;
#[cfg(not(target_arch = "wasm32"))]
mod book_safety;
#[cfg(target_arch = "wasm32")]
mod browser_print;
mod caret_line_end;
mod character_style_from_selection;
mod close_retention;
#[cfg(not(target_arch = "wasm32"))]
mod collection_state_atomicity;
mod combined_close_glyph;
#[cfg(not(target_arch = "wasm32"))]
mod compose_using;
#[cfg(not(target_arch = "wasm32"))]
mod dictionary_install;
#[cfg(not(target_arch = "wasm32"))]
mod distribute_locks;
mod export_page_input;
mod find_footnotes;
mod insert_pages_bounds;
mod insert_pages_parent;
#[cfg(not(target_arch = "wasm32"))]
mod layer_delete_unused;
#[cfg(not(target_arch = "wasm32"))]
mod layer_merge_descendants;
mod param_keys;
mod pdf_backend;
#[cfg(not(target_arch = "wasm32"))]
mod pdf_flatten_print_regressions;
mod preflight_resolution;
mod primary_frame_columns;
mod removed_words;
#[cfg(not(target_arch = "wasm32"))]
mod save_readability;
#[cfg(not(target_arch = "wasm32"))]
mod save_state_atomicity;
#[cfg(not(target_arch = "wasm32"))]
mod scripting_guide;
#[cfg(not(target_arch = "wasm32"))]
mod settings_lock;
mod stroke_tint_range;
mod table_layout;
mod text_decorations;
mod text_frame_options_enabled;
mod text_insert_memory;
mod text_thread_regressions;
mod thread_color_safety;
#[cfg(not(target_arch = "wasm32"))]
mod user_dictionaries;

#[cfg(not(target_arch = "wasm32"))]
mod save_conflict;
