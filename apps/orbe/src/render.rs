//! What `orbe render` asks a session's process for, the same on each side of the socket.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What `orbe render` asks for. `out` is the file's absolute path and `shown` its path as the
/// client named it.
#[derive(Debug, Serialize, Deserialize)]
pub struct Render {
    pub out: PathBuf,
    pub shown: String,
    pub view: RenderView,
    pub focus: Option<String>,
    pub labels: RenderLabels,
    pub pieces: RenderPieces,
    pub width: usize,
    pub height: usize,
    pub card: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum RenderView {
    Iso,
    Top,
    Front,
    /// From the top, with the board turned over to its copper side.
    Under,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum RenderLabels {
    Parts,
    Holes,
    Pins,
    None,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum RenderPieces {
    See,
    Solid,
    Hide,
    Cut,
}
