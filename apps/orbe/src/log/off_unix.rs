//! The log where there is no Unix: it keeps nothing, and `orbe log` says so.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

pub(crate) fn log(_what: Option<&str>, json: bool) -> ExitCode {
    crate::usage_exit("`orbe log` needs Unix for now", json)
}

pub(crate) fn begin(_args: &[OsString]) {}

pub(crate) fn said(_to_stderr: bool, _text: &str) {}

pub(crate) fn write(to_stderr: bool, text: &str) {
    match to_stderr {
        true => std::eprint!("{text}"),
        false => std::print!("{text}"),
    }
}

pub(crate) fn picture(_path: &Path) {}

pub(crate) fn end(code: u8) -> u8 {
    code
}
