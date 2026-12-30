//! The live commands as one typed table, and the session loop that runs them on one engine
//! session. `orbe test` runs it in-process, and a per-session background process runs it for
//! the live commands.

mod built;
mod command;
mod condition;
mod currents;
mod digit;
mod duration;
mod layout;
mod live;
mod reply;
mod target;
pub mod test;
#[cfg(test)]
mod typescript;
pub mod verdict;
pub mod viewer;

/// A command failed.
pub const EXIT_FAILED: u8 = 1;
/// The command line is not one this orbe runs.
pub const EXIT_USAGE: u8 = 2;
/// A file or a socket could not be read or written.
pub const EXIT_IO: u8 = 3;
/// The session's process is gone.
pub const EXIT_LOST: u8 = 4;

pub use built::{ModelGeometry, ModelTree, Primitive, TreeNode, model_geometry, model_size};
pub use command::{
    COMMANDS, Command, ParamSet, Spec, Step, Touch, UNTIL_TIMEOUT, WorldSet, spec, takes_text,
};
pub use condition::{Amount, Condition, Needle, Op, Rgb, State as Want, Unit};
pub use duration::{Duration, ms_text, ms_value, shown as time_text};
pub use layout::{LayoutAtError, layout_at};
pub use live::Against;
#[cfg(debug_assertions)]
#[doc(hidden)]
pub use live::scenes_built;
pub use live::{
    BRIGHTNESS_WINDOW, Channels, EDGES, EVENTS, FrameState, Glass, Live, NetworkLines, PAGE_PRESS,
    Pace, Progress, SERIAL_LINES, SPEED_SHOWN_AFTER, STEP_BUDGET, Sample, StepTimeoutHint,
    TEST_STEP_BUDGET, TOUCH_REPORT, Taken, below_real_time, narrow, not_checked, real_time_text,
    speed_note, test_step_budget,
};
pub use orbe_engine::Places;
pub use orbe_engine::diagnostic::Group;
pub use orbe_scene::Files;
pub use reply::{
    CardFile, CardFiles, Change, Check, ChipTime, Code, Colors, Data, Diagnostic, Error, Finding,
    Glass565, Got, LedRead, Level, Light, Met, NO_ODDS, NearRead, PartState, Place, PortSerial,
    Reading, Reply, Screen, Share, Show, Snapshot, State, Stepped, current, fix_text, grouped,
    hinted_once, margin_json, not_checked_line, number, serial_file,
};
pub use target::{Reads, Ref, Target, model_reports, read_line, read_refs, reads, resolve};
