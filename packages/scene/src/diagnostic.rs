//! Findings, each with a code from investigation 4's errors table and a place in a file.

use std::fmt;

use orbe_engine::diagnostic::Group;

use crate::source::{Sources, Span};
use crate::text::{Rank, Text};

/// What a finding is about. Every code is an error except [`Code::NoSupply`] and a
/// [`Lint`], which are warnings and never block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Code {
    /// The file is not the dialect, or a value has the wrong JSON shape or an unknown key.
    Syntax,
    Format,
    Name,
    Duplicate,
    Type,
    Role,
    UnknownRef,
    UnknownPin,
    Param,
    /// A `world` quantity the table lacks, a value outside its range, or a step out of order.
    World,
    /// A `network` value outside its rule, or a second access point.
    Network,
    Layout,
    Wires,
    NotSimulated,
    Ground,
    /// Two supplies with no resistance hold the same two nets, which no solve can share out.
    TwoSupplies,
    /// A chip that runs firmware whose supply pins reach no source, so it stays off. A warning.
    NoSupply,
    /// A part reaches itself, nests more than [`crate::DEEPEST`] levels, or holds more than
    /// [`crate::MOST_INSIDE`] parts.
    Cycle,
    NameTooLong,
    PartMissing,
    FirmwareMissing,
    /// A part file's `format` is older or newer than the formats this binary reads.
    PartFormat,
    /// A part's engine model `kind` is not one this binary lets a part name.
    EngineModel,
    /// A project file that exists could not be read.
    Io,
    /// `orbe.jsonc` does not read, or asks for a newer orbe.
    ProjectFile,
    /// The engine refused a value the reader wrote, and no param set it. The engine's own code.
    Engine(&'static str),
    Lint(Lint),
}

/// A lint rule: the scene checks, and is likely wrong or unclear.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lint {
    Unplaced,
    Unconnected,
    NoModel,
    /// The engine's own static check.
    Floating,
    LedNoResistor,
    /// Two pins of one part in one breadboard strip.
    Shorted,
    /// A part does not match the footprint it is soldered on: its leads, their order or its size.
    Footprint,
    /// A wire end or seated lead sits in a breadboard hole that another part's body covers, or a
    /// wire ends on a leg that fills its hole.
    CoveredHole,
    /// A wire joins two ends the breadboard already joins.
    IdleWire,
    /// Two placed parts overlap in space.
    Overlap,
    /// A printed part's mesh enters another part's keepout.
    Keepout,
    /// A part's body cuts into a printed part's mesh. Two printed parts are not checked against
    /// each other's bodies.
    Fit,
    /// A printed part's mesh cannot be read, or is not a set of solids that do not meet, so its
    /// fit is not checked or not all of it is.
    FitUnchecked,
    /// A wire to a part on a moving joint is drawn at the joint's rest.
    MovingWire,
    /// A part's file, its model or its anchors do not agree, so a pin has no place or nothing is
    /// drawn.
    PartFile,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Syntax => "scene.syntax",
            Code::Format => "scene.format",
            Code::Name => "scene.name",
            Code::Duplicate => "scene.duplicate",
            Code::Type => "scene.type",
            Code::Role => "scene.role",
            Code::UnknownRef => "scene.unknown_ref",
            Code::UnknownPin => "scene.unknown_pin",
            Code::Param => "scene.param",
            Code::World => "scene.world",
            Code::Network => "scene.network",
            Code::Layout => "scene.layout",
            Code::Wires => "scene.wires",
            Code::NotSimulated => "not_simulated",
            Code::Ground => "scene.ground",
            Code::TwoSupplies => "scene.two_supplies",
            Code::NoSupply => "scene.no_supply",
            Code::Cycle => "scene.cycle",
            Code::NameTooLong => "scene.name_too_long",
            Code::PartMissing => "part_missing",
            Code::FirmwareMissing => "firmware_missing",
            Code::PartFormat => "part_format",
            Code::EngineModel => "engine_model",
            Code::Io => "io_error",
            Code::ProjectFile => "project_file",
            Code::Engine(code) => code,
            Code::Lint(Lint::Unplaced) => "scene.unplaced",
            Code::Lint(Lint::Unconnected) => "scene.unconnected",
            Code::Lint(Lint::NoModel) => "scene.no_model",
            Code::Lint(Lint::Floating) => "net.floating",
            Code::Lint(Lint::LedNoResistor) => "scene.led_no_resistor",
            Code::Lint(Lint::Shorted) => "scene.shorted",
            Code::Lint(Lint::Footprint) => "scene.footprint",
            Code::Lint(Lint::CoveredHole) => "scene.covered_hole",
            Code::Lint(Lint::IdleWire) => "scene.idle_wire",
            Code::Lint(Lint::Overlap) => "scene.overlap",
            Code::Lint(Lint::Keepout) => "scene.keepout",
            Code::Lint(Lint::Fit) => "scene.fit",
            Code::Lint(Lint::FitUnchecked) => "scene.fit_unchecked",
            Code::Lint(Lint::MovingWire) => "scene.moving_wire",
            Code::Lint(Lint::PartFile) => "scene.part_file",
        }
    }

    pub fn severity(self) -> &'static str {
        match self {
            Code::NoSupply | Code::Lint(_) => "warning",
            _ => "error",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One finding, placed at a file, line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    /// The path from the project root, the scene's folder.
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: String,
    /// The engine refs a warning an `accept` entry may cover is about, such as `#led1`. Empty
    /// for any other finding.
    pub refs: Vec<String>,
}

impl Diagnostic {
    /// It as `orbe check` prints it, `scene.jsonc:4:23: error[part_missing]: ...` and its hint.
    pub fn text(&self) -> Text {
        let severity = self.code.severity();
        let said = format!("{severity}[{}]: {}", self.code, self.message);
        let place = format!("{}:{}:{}", self.file, self.line, self.column);
        let rank = Rank::of(severity, Group::of(self.code.as_str()));
        let whole = format!("{place}: {said}\n  hint: {}", self.hint);
        Text::finding(rank, said, whole)
    }

    /// Each of `found` as [`Diagnostic::text`] gives it, one per line, for a message.
    pub fn list(found: &[Diagnostic]) -> String {
        let texts: Vec<Text> = found.iter().map(Diagnostic::text).collect();
        let lines: Vec<&str> = texts.iter().map(Text::as_str).collect();
        lines.join("\n")
    }
}

#[derive(Clone)]
pub(crate) struct Finding {
    code: Code,
    span: Span,
    message: String,
    hint: String,
    refs: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Findings(Vec<Finding>);

/// Proof that a finding was pushed. Only [`Findings::since`] makes one, so whatever holds it
/// is explained by a finding the reader reports.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reported(());

impl Findings {
    pub(crate) fn push(
        &mut self,
        code: Code,
        span: Span,
        message: impl Into<String>,
        hint: String,
    ) {
        self.push_about(code, span, message, hint, Vec::new());
    }

    /// [`Findings::push`] for a warning about `refs`, the engine refs an `accept` entry names
    /// to cover it.
    pub(crate) fn push_about(
        &mut self,
        code: Code,
        span: Span,
        message: impl Into<String>,
        hint: String,
        refs: Vec<String>,
    ) {
        self.0.push(Finding {
            code,
            span,
            message: message.into(),
            hint,
            refs,
        });
    }

    /// The first finding pushed, with its span, its line and its message.
    pub(crate) fn first(&self, sources: &Sources) -> Option<(Span, usize, &str)> {
        let first = self.0.first()?;
        let (line, _) = sources.line_col(first.span);
        Some((first.span, line, &first.message))
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Proof of a finding pushed after `mark`, a [`Findings::len`] taken earlier.
    pub(crate) fn since(&self, mark: usize) -> Option<Reported> {
        (self.0.len() > mark).then_some(Reported(()))
    }

    /// A copy of every finding pushed after `mark`, in that order.
    pub(crate) fn copied_since(&self, mark: usize) -> Vec<Finding> {
        self.0[mark..].to_vec()
    }

    /// The message of each finding with `code` pushed after `mark`, in that order.
    pub(crate) fn messages_since(&self, mark: usize, code: Code) -> Vec<String> {
        self.0[mark..]
            .iter()
            .filter(|finding| finding.code == code)
            .map(|finding| finding.message.clone())
            .collect()
    }

    /// Pushes `findings` in order.
    pub(crate) fn extend_from(&mut self, findings: &[Finding]) {
        self.0.extend_from_slice(findings);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// There are findings, and each has `code`.
    pub(crate) fn only(&self, code: Code) -> bool {
        !self.0.is_empty() && self.0.iter().all(|finding| finding.code == code)
    }

    /// Placed, sorted by file, line and column, with repeats dropped. A part used several times
    /// reports a finding inside it once.
    pub(crate) fn into_diagnostics(self, sources: &Sources) -> Vec<Diagnostic> {
        let spans: Vec<Span> = self.0.iter().map(|f| f.span).collect();
        let placed = sources.line_cols(&spans);
        let mut out: Vec<Diagnostic> = self
            .0
            .into_iter()
            .zip(placed)
            .map(|(f, (line, column))| Diagnostic {
                code: f.code,
                file: sources.file(f.span.file).display.clone(),
                line,
                column,
                message: f.message,
                hint: f.hint,
                refs: f.refs,
            })
            .collect();
        out.sort_by(|a, b| {
            (&a.file, a.line, a.column, a.code, &a.message)
                .cmp(&(&b.file, b.line, b.column, b.code, &b.message))
        });
        out.dedup();
        out
    }
}
