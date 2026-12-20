//! Headless DesignCraft (`designcraft-cli`). [`run`] is the whole program, so it can be tested in-process as well as
//! through the binary; `designcraft-cli --help` lists the subcommands. The conventions are RFC-0018's: exit 0, 1 (a
//! command failed) or 2 (a usage error), results on stdout, `error: <message>` on stderr. The synthetic stress
//! document of `designcraft-cli perf` ([`stress`]) is shared with the PDF export benchmark (`examples/pdf_export.rs`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod stress;

mod args;
mod commands;
mod error;
mod perf;

use std::ffi::OsString;
use std::io::Write;

use error::CliError;

pub use args::command;

/// Where a command writes: results to `out`, diagnostics and progress to `err`.
pub(crate) struct Io<'a> {
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// Writes a line of results; fails with [`CliError::Stdout`], which `run` turns into a quiet end for a closed pipe
/// (`designcraft-cli commands | head`) and a message for any other error.
macro_rules! outln {
    ($io:expr, $($arg:tt)*) => {
        writeln!($io.out, $($arg)*).map_err($crate::error::CliError::Stdout)?
    };
}

/// Writes a line of progress or a warning; a closed stderr is not worth an error.
macro_rules! errln {
    ($io:expr, $($arg:tt)*) => {
        drop(writeln!($io.err, $($arg)*))
    };
}

pub(crate) use {errln, outln};

/// Run the CLI on its arguments (without the program name), writing results to `out` and diagnostics to `err`.
/// Returns the process exit code: 0 on success, 1 when a command failed, 2 for a usage error. Help and the version
/// go to `out`, exit 0.
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    // The Launcher's nightly-v1 profile is a desktop-only contract. Never let its arguments fall
    // through to the CLI's directory and credential discovery (which would read the stable
    // profile), and answer before any subcommand parses them. A file name after `--` is a file.
    if args.iter().take_while(|arg| *arg != "--").any(|arg| {
        let arg = arg.to_string_lossy();
        arg == "--launch-profile" || arg == "--profile-root" || arg.starts_with("--launch-profile=") || arg.starts_with("--profile-root=")
    }) {
        let _ = writeln!(err, "error: nightly-v1 is supported only by the DesignCraft desktop launcher protocol");
        return 2;
    }
    // Help and the version (`help`, `-h`, `<subcommand> --help`, `-V`) come back as errors too.
    let cli = match args::parse(&args) {
        Ok(cli) => cli,
        Err(e) if e.use_stderr() => {
            // A usage error: a closed stderr leaves nothing to report it to.
            let _ = write!(err, "{}", e.render());
            return e.exit_code();
        }
        Err(e) => {
            // Help or the version, on stdout: a closed pipe ends quietly, any other failure is reported and fails.
            return match write!(out, "{}", e.render()).and_then(|()| out.flush()) {
                Ok(()) => e.exit_code(),
                Err(w) if w.kind() == std::io::ErrorKind::BrokenPipe => e.exit_code(),
                Err(w) => {
                    let _ = writeln!(err, "error: {}", CliError::Stdout(w));
                    1
                }
            };
        }
    };
    // The spelling dictionaries the settings folder holds, for the commands that check spelling. Help and the
    // version return above, before the settings folder is resolved (that can create it, a portable install).
    designcraft_engine::cmd::spelling::use_settings_dictionaries(designcraft_engine::profile::settings_dir());
    // The fonts in the settings folder's app fonts folder, for every document (`font.appFolder`).
    designcraft_engine::profile::use_settings_fonts(designcraft_engine::profile::settings_dir());
    let mut io = Io { out, err };
    let result = match commands::dispatch(cli.command, &mut io) {
        Ok(()) => Ok(0),
        // A reader that stopped early (a closed pipe) ends the program quietly, as ripgrep does.
        Err(CliError::Stdout(e)) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(0),
        Err(e) => {
            errln!(io, "error: {e}");
            return 1;
        }
    };
    // The help/version path already flushes; do the same after a command so a late write error is reported.
    match result.and_then(|code| match io.out.flush() {
        Ok(()) => Ok(code),
        Err(w) if w.kind() == std::io::ErrorKind::BrokenPipe => Ok(code),
        Err(w) => Err(w),
    }) {
        Ok(code) => code,
        Err(w) => {
            errln!(io, "error: {}", CliError::Stdout(w));
            1
        }
    }
}
