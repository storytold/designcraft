//! DesignCraft in the browser.
//!
//! Runs the same [`designcraft_ui_egui::DesignApp`] as the desktop app through eframe's web
//! runner (wgpu: WebGPU where available, WebGL2 otherwise). Build with `trunk build --release`
//! from this directory (output in `dist/web`).
//!
//! Differences from the desktop app:
//! - no TCP control channel (browsers can't listen on sockets); `window.designcraft` (`api`) drives the
//!   same control channel from the page instead;
//! - File → Open / Place use the browser file picker; bytes arrive asynchronously through
//!   `Services::inbox` (`.designcraft` → `file.openBytes`, images → `file.place`);
//! - Save and Export trigger a browser download (Save in the format Preferences › File Handling
//!   chooses);
//! - the Preferences dialog's settings and the interface preferences (language, scale,
//!   workspaces) live in the browser's local storage (`prefs_store`), as the desktop app keeps
//!   them in `prefs.json` and `ui.json`, and so do the named presets (`sections`);
//! - dropped files are read asynchronously by `web::WebShell` and delivered through the inbox;
//! - linked graphics can't be read from their paths (an IDML's Links folder): they show as
//!   missing, and relink from files handed over instead (Links › Relink… and Relink to Folder…
//!   pick the files, `links.relinkFiles`).
//!
//! URL query flags: `?webgl` forces the WebGL2 backend instead of WebGPU; `?sample` opens the
//! sample magazine on start. Flags match case-sensitive, percent-decoded query keys; values
//! are ignored and repeated keys have the same presence semantics (`?sample=false` enables it).
//!
//! Document fonts: a browser can't look beside a file it opens, so a package's `Document Fonts`
//! come with the package: File › Open Package Folder… or a dropped folder
//! (`Services::pick_folder`, delivered as `folder:…` files), a zipped package through Open…, or
//! Find Font's Choose the Document's Folder… for a document opened by itself.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(any(target_arch = "wasm32", test))]
mod browser_policy;

#[cfg(target_arch = "wasm32")]
mod api;

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
mod sections;

#[cfg(any(target_arch = "wasm32", test))]
mod graphics;

#[cfg(any(target_arch = "wasm32", test))]
mod prefs_store;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("designcraft-web only runs in the browser: build it with `trunk build --release` in apps/designcraft-web");
}
