//! `orbe test`: each test file is a transcript of live commands, run in a fresh session and
//! stopped at its first failed line.

use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use orbe_scene::Files;

use crate::command::{Command, Step};
use crate::condition::Condition;
use crate::duration::Duration as Simulated;
use crate::live::{Against, Live, StepTimeoutHint, TEST_STEP_BUDGET};
use crate::reply::{Check, Code, Data, Error, Reply};
use crate::verdict::{Asked, Seen};

/// Progress of a running `step` line inside a test file.
#[derive(Clone, Copy, Debug)]
pub struct StepUpdate<'a> {
    pub line: usize,
    pub text: &'a str,
    pub t_ps: u64,
    pub end_ps: u64,
    pub elapsed: Duration,
    pub phase: StepPhase,
}

/// Where a `step` line is when it reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepPhase {
    /// It is about to run, at the time the line before it left. `end_ps` is that time too.
    Start,
    /// It finished a slice.
    Slice,
    /// It returned, passed or not.
    End,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub number: usize,
    pub text: String,
    pub reply: Reply,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub file: PathBuf,
    /// Each scene the test opened, in the order it opened them.
    pub scenes: Vec<String>,
    /// Every line that ran. The last one failed when the test failed.
    pub lines: Vec<Line>,
    /// Why the file as a whole did not run, such as a file with no commands.
    pub refused: Option<Reply>,
    /// What each scene it opened showed, read as it closed or as the test ended.
    pub seen: Vec<Seen>,
    /// The file the new screen of the failed line goes to, when it failed on one.
    pub change: Option<Against>,
    /// Each screen a line read against a file the run accepts.
    pub looks: Vec<Look>,
}

/// The screen at the line `line`, against a file the run accepts a new screen for.
#[derive(Clone, Debug)]
pub struct Look {
    pub line: usize,
    pub screen: Against,
    /// Whether the file held another screen, or was not there.
    pub accepted: bool,
}

/// The files a run can save that the `expect` line `line` compares a screen with.
pub fn screens(line: &str) -> Vec<String> {
    let Ok(Some(Command::Expect(Condition::Shows(_, files)))) = Command::parse(line, Path::new(""))
    else {
        return Vec::new();
    };
    files.into_iter().filter(|file| is_screen(file)).collect()
}

fn is_screen(file: &str) -> bool {
    file.ends_with(".screen") || file.ends_with(".rgb565")
}

/// Reads the screen of an `expect` line that `shows` a file, after its `reply`. A new screen of a
/// file in `accept` passes the line. Any other one the line failed on is given back.
fn look(
    live: &mut Live,
    command: &Command,
    accept: &[String],
    line: usize,
    reply: &mut Reply,
    looks: &mut Vec<Look>,
) -> Option<Against> {
    let Command::Expect(condition @ Condition::Shows(r, files)) = command else {
        return None;
    };
    if reply.ok() && accept.is_empty() {
        return None;
    }
    let mut all = live.against(r, files);
    let named = |screen: &Against| accept.contains(&screen.file);
    let look = |screen, accepted| Look {
        line,
        screen,
        accepted,
    };
    if reply.ok() {
        all.retain(|screen| screen.differ() == Some(0));
        // The line rests on a file only when no other fits.
        if all.iter().all(named) {
            looks.extend(all.into_iter().map(|screen| look(screen, false)));
        }
        return None;
    }
    let before = |new: &Against| {
        let mut screens = looks.iter().map(|look| &look.screen);
        screens.find(|old| old.file == new.file)
    };
    // Among several files, one keeps the first screen it had in this test.
    let free = |new: &Against| before(new).is_none_or(|old| old.now == new.now);
    all.retain(|new| is_screen(&new.file) && (files.len() == 1 || free(new)));
    let again = all
        .iter()
        .position(|new| named(new) && before(new).is_some());
    let Some(at) = again.or_else(|| all.iter().position(named)) else {
        return all.into_iter().next();
    };
    looks.push(look(all.swap_remove(at), true));
    *reply = live.report(Data::Checked(Check {
        passed: true,
        expected: condition.to_string(),
        actual: "a new screen, accepted".to_string().into(),
        near: None,
        notes: Vec::new(),
    }));
    None
}

impl Report {
    /// Fails a test that passed only on a new screen that was not saved in the end.
    pub fn not_accepted(&mut self) {
        let look = self.looks.iter().find(|look| look.accepted);
        if let Some(look) = look.filter(|_| self.refused.is_none() && self.failure().is_none()) {
            let message = format!(
                "{} was not accepted at line {}",
                look.screen.file, look.line
            );
            let live = Live::new("", Files::disk());
            self.refused = Some(live.refuse(Error::new(Code::NoReading, message, "")));
        }
    }

    /// No line failed, and no scene showed a build problem that nothing accepted or expected.
    pub fn passed(&self) -> bool {
        self.refused.is_none() && self.failure().is_none() && self.problems().is_empty()
    }

    /// Each build problem its scenes showed that no `accept` covers and no `expect warning`
    /// line asked for, one per code, rule or kind of crash, and name. A failed line's own reply already prints its
    /// fault, so a fault is left out.
    pub fn problems(&self) -> Vec<&crate::reply::Diagnostic> {
        let fault = self.failure().is_some_and(|line| {
            line.reply
                .error
                .as_ref()
                .is_some_and(|e| e.code == Code::Faulted || e.code == Code::Stopped)
        });
        let mut shown: Vec<(&str, &str, String, &str)> = Vec::new();
        let mut out = Vec::new();
        for d in self.seen.iter().flat_map(|seen| &seen.warnings) {
            if crate::verdict::kind(d) != crate::verdict::Kind::Problem
                || (fault && d.json["severity"] == "error")
            {
                continue;
            }
            let key = (
                d.code.as_str(),
                d.about(),
                d.json["refs"].to_string(),
                d.source.as_str(),
            );
            if !shown.contains(&key) {
                shown.push(key);
                out.push(d);
            }
        }
        out
    }

    /// The run ended at something orbe does not run, so it says nothing of the build past it.
    pub fn stopped(&self) -> bool {
        self.failure().is_some_and(|line| {
            line.reply
                .error
                .as_ref()
                .is_some_and(|error| error.code == Code::Stopped)
        })
    }

    /// The scene the test last opened, when it opened one.
    pub fn scene(&self) -> Option<&str> {
        self.scenes.last().map(String::as_str)
    }

    /// Each warning the test's lines raised, in order, one line for a warning shared by
    /// several copies of a part. Each one says what it said as its scene closed or the test
    /// ended, since a line lists it only as it appears. A failed line's own reply already prints
    /// its warnings, so they are left out.
    pub fn warnings(&self) -> Vec<String> {
        let failed = self.failure().map(|line| line.number);
        let mut opened = 0;
        let mut all: Vec<&crate::reply::Diagnostic> = Vec::new();
        for line in &self.lines {
            opened += usize::from(matches!(line.reply.data, Data::Opened { .. }));
            if Some(line.number) == failed {
                continue;
            }
            let last = opened.checked_sub(1).and_then(|n| self.seen.get(n));
            for listed in line.reply.warnings() {
                let now = last.and_then(|seen| listed.latest(&seen.warnings));
                let now = now.unwrap_or(listed);
                if !all.iter().any(|&d| std::ptr::eq(d, now)) {
                    all.push(now);
                }
            }
        }
        (crate::reply::grouped(&all).iter().flatten())
            .map(|line| line.as_str().to_string())
            .collect()
    }

    pub fn failure(&self) -> Option<&Line> {
        self.lines.last().filter(|line| !line.reply.ok())
    }

    /// The test stopped at a `step` that ran out of wall time. That is a timeout, not a failed
    /// check: the run says nothing of the circuit past the time it reached.
    pub fn timed_out(&self) -> bool {
        self.failure().is_some_and(|line| {
            line.reply
                .error
                .as_ref()
                .is_some_and(|error| error.code == Code::StepTimeout)
        })
    }

    /// `orbe check`'s exit codes: 0 when it passed, 1 for a failed check or any other refusal
    /// at run time, 2 for a malformed line or file, 3 for an io error.
    pub fn exit(&self) -> u8 {
        match self
            .refused
            .as_ref()
            .or_else(|| self.failure().map(|line| &line.reply))
        {
            Some(reply) => reply.exit(),
            None if self.problems().is_empty() => 0,
            None => crate::EXIT_FAILED,
        }
    }
}

/// A scene's findings with each test threshold its `expect` lines came close to.
fn with_test_near(
    seen: Option<crate::verdict::Seen>,
    test_near: &mut Vec<crate::reply::NearRead>,
) -> Option<crate::verdict::Seen> {
    let mut seen = seen?;
    seen.near.append(test_near);
    Some(seen)
}

/// Whether another `expect` line holds the same reading from the other side, so that the two
/// make a range a reading can sit in, such as `@led1.i > 5mA` with `@led1.i < 6mA`, or
/// `@enc.angle >= 36deg` with `@enc.angle <= 36deg`. A bracket pair is a range the test wants
/// hit, so neither end counts as a threshold to stay clear of. Two checks that make no range,
/// such as `@servo.angle < 15deg` and later `@servo.angle > 165deg`, are each a one-sided
/// threshold.
fn bracketed(
    parsed: &[Result<Option<Command>, String>],
    r: &crate::target::Ref,
    op: crate::condition::Op,
    amount: &crate::condition::Amount,
) -> bool {
    use crate::condition::{Condition, Op};
    let below = |op: Op| matches!(op, Op::Lt | Op::Le);
    let inclusive = |op: Op| matches!(op, Op::Le | Op::Ge);
    parsed.iter().any(|line| match line {
        Ok(Some(Command::Expect(Condition::Compare(other, other_op, other_amount))))
            if other == r && below(*other_op) != below(op) =>
        {
            let (low, high) = if below(op) {
                (other_amount.value, amount.value)
            } else {
                (amount.value, other_amount.value)
            };
            low < high || (low == high && inclusive(op) && inclusive(*other_op))
        }
        _ => false,
    })
}

/// Runs a test file's text on a scene in `files` with the default [`TEST_STEP_BUDGET`] wall-time
/// limit per `step`. Paths in it start from `root`, the project folder above `tests/`.
pub fn run(files: Files, file: &Path, text: &str, root: &Path) -> Report {
    run_with(files, file, text, root, TEST_STEP_BUDGET, &[], &mut |_| {})
}

/// Runs a test file's text on a scene in `files`, holding each `step` to `step_budget` of wall
/// time and calling `on_step` as each `step` starts, after each of its slices, and as it
/// returns. Paths in it start from `root`, the project folder above `tests/`. A new screen of a
/// file in `accept` passes its line, and nothing is saved.
pub fn run_with(
    files: Files,
    file: &Path,
    text: &str,
    root: &Path,
    step_budget: Duration,
    accept: &[String],
    on_step: &mut dyn FnMut(StepUpdate<'_>),
) -> Report {
    let mut live = Live::new(file.display().to_string(), files.clone());
    let mut scenes = Vec::new();
    let mut lines = Vec::new();
    let mut checked = false;
    let mut seen = Vec::new();
    let mut expected: Vec<Asked> = Vec::new();
    let (mut change, mut looks) = (None, Vec::new());
    let mut test_near: Vec<crate::reply::NearRead> = Vec::new();
    let parsed: Vec<_> = text
        .lines()
        .map(|line| Command::parse(line, root).and_then(|c| own_scene(&files, c, root)))
        .collect();
    let test_name = file.display().to_string();
    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line_text = line.trim();
        let mut reply = match parsed[index].clone() {
            Ok(None) => continue,
            Ok(Some(Command::Play | Command::Pause)) => live.refuse(Error::new(
                Code::Usage,
                "`play` and `pause` pace time to the wall clock, which a test does not run on",
                "advance time with `step`, such as `step 100ms`",
            )),
            Ok(Some(command)) => {
                if matches!(command, Command::Expect(_)) {
                    checked = true;
                }
                if matches!(command, Command::Open(_) | Command::Close) {
                    seen.extend(with_test_near(live.seen(&expected), &mut test_near));
                    expected.clear();
                }
                let stepping = matches!(command, Command::Step(_));
                let before_ps = lines.last().map_or(0, |line: &Line| line.reply.t_ps);
                if stepping {
                    on_step(StepUpdate {
                        line: line_number,
                        text: line_text,
                        t_ps: before_ps,
                        end_ps: before_ps,
                        elapsed: Duration::ZERO,
                        phase: StepPhase::Start,
                    });
                }
                let mut reply = live.run_with_budget(
                    &command,
                    step_budget,
                    StepTimeoutHint::Test,
                    &mut |progress, elapsed| {
                        on_step(StepUpdate {
                            line: line_number,
                            text: line_text,
                            t_ps: progress.t_ps(),
                            end_ps: progress.end_ps,
                            elapsed,
                            phase: StepPhase::Slice,
                        });
                        ControlFlow::Continue(())
                    },
                );
                if stepping {
                    on_step(StepUpdate {
                        line: line_number,
                        text: line_text,
                        t_ps: reply.t_ps,
                        end_ps: reply.t_ps,
                        elapsed: Duration::ZERO,
                        phase: StepPhase::End,
                    });
                }
                change = look(
                    &mut live,
                    &command,
                    accept,
                    line_number,
                    &mut reply,
                    &mut looks,
                );
                reply
            }
            Err(reason) => live.refuse(Error::new(Code::Usage, reason, "")),
        };
        if let Data::Opened { scene, .. } = &reply.data {
            scenes.retain(|seen| seen != scene);
            scenes.push(scene.clone());
        }
        let ok = reply.ok();
        if ok
            && let Ok(Some(Command::Expect(crate::condition::Condition::Warning {
                code,
                rule,
                on,
            }))) = &parsed[index]
        {
            expected.push(Asked {
                code: code.clone(),
                rule: rule.clone(),
                name: on.path(),
            });
        }
        // A bracket pair's ends are no thresholds to stay clear of, so the reply drops their
        // near note too, as the verdict does.
        if let Data::Checked(check) = &mut reply.data
            && check.near.is_some()
            && let Ok(Some(Command::Expect(crate::condition::Condition::Compare(r, op, amount)))) =
                &parsed[index]
            && bracketed(&parsed, r, *op, amount)
        {
            check.near = None;
        }
        if let Data::Checked(check) = &reply.data
            && let Some(near) = &check.near
            && let Ok(Some(Command::Expect(crate::condition::Condition::Compare(r, ..)))) =
                &parsed[index]
        {
            test_near.push(crate::reply::NearRead::of_test(
                &r.path(),
                &check.expected,
                near.reading,
                near.threshold,
                &near.unit,
                near.share,
                reply.t_ps,
                (&test_name, line_number),
            ));
        }
        let fixes_time = matches!(
            parsed[index],
            Ok(Some(Command::Open(_) | Command::Step(Step::Until { .. })))
        );
        if ok && fixes_time {
            live.declare(&ahead(&parsed[index + 1..], reply.t_ps));
        }
        lines.push(Line {
            number: line_number,
            text: line_text.to_string(),
            reply,
        });
        if !ok {
            break;
        }
    }
    seen.extend(with_test_near(live.seen(&expected), &mut test_near));
    if let Some(seen) = seen.last_mut() {
        let after = lines.last().map_or(0, |line| line.number);
        seen.not_reached = live.aimed(parsed[after..].iter().flatten().flatten());
    }
    let refused = if lines.is_empty() {
        Some(live.refuse(Error::new(
            Code::Usage,
            format!("{} has no commands", file.display()),
            "write live commands with `expect` lines, such as `open` and `expect @led1 off`",
        )))
    } else if lines.last().is_some_and(|line| line.reply.ok()) && !checked {
        Some(live.refuse(Error::new(
            Code::Usage,
            format!(
                "{} has no `expect` line, so it checks nothing",
                file.display()
            ),
            "add an `expect` line, such as `expect @led1 off` or `expect no diagnostics`",
        )))
    } else {
        None
    };
    Report {
        file: file.to_path_buf(),
        scenes,
        lines,
        refused,
        seen,
        change,
        looks,
    }
}

/// The inputs the lines after a time the test reached at `now_ps` make, each with the time it
/// runs at, up to the next line whose time is not known in advance: a `step --until`, or one
/// that opens, closes or refuses. A line that refuses ends the test, so nothing after it runs.
fn ahead(lines: &[Result<Option<Command>, String>], now_ps: u64) -> Vec<(Command, Simulated)> {
    let mut at = now_ps;
    let mut planned = Vec::new();
    for line in lines {
        match line {
            Ok(None) => {}
            Ok(Some(Command::Step(Step::For(length)))) => {
                let Some(end) = at.checked_add(length.as_ps()) else {
                    break;
                };
                at = end;
            }
            Ok(Some(
                command @ (Command::Press(_)
                | Command::Touch(_)
                | Command::Release(_)
                | Command::Set(_)
                | Command::SetParam(_)),
            )) => planned.push((command.clone(), Simulated::from_ps(at))),
            Ok(Some(
                Command::Get(_)
                | Command::GetPixels(_)
                | Command::GetSerial(_)
                | Command::GetWorld(_)
                | Command::GetNetwork { .. }
                | Command::SetNetwork { .. }
                | Command::Publish { .. }
                | Command::Snapshot
                | Command::Expect(_),
            )) => {}
            Ok(Some(
                Command::Open(_)
                | Command::Close
                | Command::Play
                | Command::Pause
                | Command::Step(Step::Until { .. }),
            ))
            | Err(_) => break,
        }
    }
    planned
}

/// The command as a test runs it: an `open` names a scene in the test's project folder `root`
/// by its file name, and that scene is inside the folder, so a test reads only its own
/// project.
fn own_scene(
    files: &Files,
    command: Option<Command>,
    root: &Path,
) -> Result<Option<Command>, String> {
    let Some(Command::Open(scene)) = &command else {
        return Ok(command);
    };
    let written = scene.strip_prefix(root).unwrap_or(scene);
    let mut names = written.components().filter(|c| *c != Component::CurDir);
    let by_name = matches!(
        (names.next(), names.next()),
        (Some(Component::Normal(_)), None)
    );
    if by_name && !matches!(files.reach_inside(scene, root), Ok(None)) {
        return Ok(command);
    }
    Err(format!(
        "`{}` is not a scene in the project's folder, and a test opens only those, by name, such as `open scene.jsonc`",
        written.display()
    ))
}

/// A test file and its project folder, as paths from the working folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Located {
    pub file: PathBuf,
    pub root: PathBuf,
    /// The file as a path from `root`, the one read.
    pub rel: PathBuf,
}

impl Located {
    /// The test's text, read only inside its project the way a scene's files are. `Ok(None)`
    /// when a link leads it out of the project.
    pub fn read(&self, files: &Files) -> std::io::Result<Option<String>> {
        let root = &self.root;
        files.read_to_string_inside(&root.join(&self.rel), root)
    }
}

/// Where a test path named on the command line leads, as [`reach`] finds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Reached {
    /// No folder on the path is a project. Nothing past it was looked at.
    NoProject,
    /// Nothing is there in the project, or a name on the way is not a folder.
    Missing,
    /// A link on the way below the project's folder leads out of it. Nothing out there was
    /// looked at.
    Out,
    /// A file or a folder in `project`.
    At {
        kind: orbe_scene::Kind,
        /// Its path with every link resolved, but a test file that is a link, named as it is.
        path: PathBuf,
        /// The project's folder, with every link resolved.
        project: PathBuf,
    },
}

/// Follows `path`, a test path named on the command line made absolute. Its project is the
/// nearest folder on the path that holds `orbe.jsonc`, or with none, the nearest that holds
/// `scene.jsonc`, the path itself when it is a folder, each followed as the system follows
/// it, as `orbe check` follows the folder of the scene it is named. So a path that is a link
/// to a project, or passes through one, runs that project, and a link of the user's own above
/// a project works. Below that folder the path is followed only inside it, and a link that
/// leads out is refused the same way, whatever it leads to or whether anything is there.
pub fn reach(path: &Path) -> Reached {
    let files = Files::disk();
    let folders: Vec<PathBuf> = on_path(path)
        .into_iter()
        .filter(|dir| std::fs::metadata(dir).is_ok_and(|meta| meta.is_dir()))
        .collect();
    let holding = |name: &str| {
        folders
            .iter()
            .rev()
            .find(|dir| {
                matches!(
                    files.reach_inside(&dir.join(name), dir),
                    Ok(Some((orbe_scene::Kind::File, _)))
                )
            })
            .cloned()
    };
    let Some(home) = holding(orbe_scene::PROJECT_FILE).or_else(|| holding("scene.jsonc")) else {
        return Reached::NoProject;
    };
    let Ok(project) = home.canonicalize() else {
        return Reached::Missing;
    };
    let inside = |path: &Path| files.reach_inside(path, &home);
    let (kind, real) = match inside(path) {
        Ok(Some(found)) => found,
        Ok(None) => return Reached::Out,
        Err(_) => return Reached::Missing,
    };
    // A test file that is a link is named where the link is, so it must sit in `tests/`.
    let path = match (kind, path.parent(), path.file_name()) {
        (orbe_scene::Kind::File, Some(dir), Some(name)) => match inside(dir) {
            Ok(Some((_, dir))) => dir.join(name),
            _ => return Reached::Missing,
        },
        _ => real,
    };
    Reached::At {
        kind,
        path,
        project,
    }
}

/// The folders `path` passes through, from the root, each as a path the system follows. A
/// `..` leaves the folder before it and the folder above that, for the folder it leads to.
fn on_path(path: &Path) -> Vec<PathBuf> {
    let mut at = PathBuf::new();
    let mut folders = Vec::new();
    for part in path.components() {
        at.push(part);
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                folders.pop();
                folders.pop();
            }
            _ => {}
        }
        folders.push(at.clone());
    }
    folders
}

/// The refusal of `named`, a test or a folder of tests reached through a link that leads out
/// of its project's folder, whatever the link leads to.
pub fn leads_out(named: &Path) -> (String, String) {
    (
        format!(
            "{} is reached through a link that leads out of the project's folder, and orbe runs only the project's own tests",
            named.display()
        ),
        "copy the tests into the project's tests/ folder".to_string(),
    )
}

/// The refusal of `named`, a test path [`reach`] found in no project. `path` is it made
/// absolute.
pub fn in_no_project(named: &Path, path: &Path) -> (String, String) {
    (
        format!("{} is in no orbe project", named.display()),
        format!(
            "its path is {}; no folder on it holds orbe.jsonc or scene.jsonc; put it in the project's tests/ folder, beside orbe.jsonc or scene.jsonc",
            path.display()
        ),
    )
}

/// A test file at `file` in `project`, as [`reach`] found them, shown as `named` from `cwd`,
/// the working folder. The file must sit under the project's `tests/`, as each is reached
/// inside the project, so a `tests/` that is a link to a folder in the project is its target.
/// A refusal is its message and hint.
pub fn locate(
    named: &Path,
    file: &Path,
    project: &Path,
    cwd: &Path,
) -> Result<Located, (String, String)> {
    let root = shown(project, cwd);
    let files = Files::disk();
    let folder = |dir: &Path| match files.reach_inside(dir, project) {
        Ok(Some((orbe_scene::Kind::Dir, real))) => Some(real),
        _ => None,
    };
    let holder = file.parent().unwrap_or(project);
    let in_tests = match (folder(&project.join("tests")), folder(holder)) {
        (Some(tests), Some(holder)) => holder.starts_with(tests),
        _ => false,
    };
    if !in_tests {
        let named_root = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &root
        };
        return Err((
            format!("{} is not in its project's tests/ folder", named.display()),
            format!(
                "its path is {}; its project is {}, the nearest folder above it with orbe.jsonc, or else scene.jsonc; put the file in {}/",
                file.display(),
                named_root.display(),
                root.join("tests").display()
            ),
        ));
    }
    Ok(Located {
        file: named.to_path_buf(),
        rel: file.strip_prefix(project).unwrap_or(file).to_path_buf(),
        root,
    })
}

/// The working folder with every symlink resolved, which a relative path starts from.
pub fn cwd() -> std::io::Result<PathBuf> {
    std::env::current_dir()?.canonicalize()
}

/// `path` from `cwd`, both resolved: below it as is, else up with `..` to a folder they share
/// below the root, else whole.
pub fn shown(path: &Path, cwd: &Path) -> PathBuf {
    if let Ok(below) = path.strip_prefix(cwd) {
        return below.to_path_buf();
    }
    let Some(common) = cwd
        .ancestors()
        .find(|dir| dir.parent().is_some() && path.starts_with(dir))
    else {
        return path.to_path_buf();
    };
    let mut up: PathBuf = cwd
        .strip_prefix(common)
        .into_iter()
        .flat_map(Path::components)
        .map(|_| Component::ParentDir)
        .collect();
    up.push(path.strip_prefix(common).unwrap_or(path));
    up
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the `expect` compare on line `number` of `text` is one end of a bracket pair.
    fn bracket(text: &str, number: usize) -> bool {
        let parsed: Vec<_> = text
            .lines()
            .map(|line| Command::parse(line, Path::new(".")))
            .collect();
        let Ok(Some(Command::Expect(Condition::Compare(r, op, amount)))) = &parsed[number - 1]
        else {
            panic!("line {number} is no compare");
        };
        bracketed(&parsed, r, *op, amount)
    }

    /// `nano-aa-pack`'s test: its pack voltage checks make ranges across steps, and its servo
    /// checks, `< 15deg` and later `> 165deg`, make none.
    #[test]
    fn a_bracket_pair_is_a_range_and_two_checks_apart_are_not() {
        let text = "open\nstep 116ms\nexpect @bat.pos > 5.98V\nexpect @bat.pos < 6.00V\n\
step 100ms\nexpect @bat.pos > 5.84V\nexpect @bat.pos < 5.90V\nstep 300ms\n\
expect @servo.angle < 15deg\nexpect @bat.pos > 5.98V\nstep 400ms\nexpect @servo.angle > 165deg\n";
        for line in [3, 4, 6, 7, 10] {
            assert!(bracket(text, line), "line {line}");
        }
        assert!(!bracket(text, 9));
        assert!(!bracket(text, 12));
    }

    /// `> 3.1V` and then `< 1V` bound a reading driven high, then low, so neither is a range.
    #[test]
    fn a_lower_bound_over_an_upper_one_is_no_bracket() {
        let text = "open\nstep 2ms\nexpect @r1.a > 3.1V\nstep 5ms\nexpect @r1.a < 1V\n";
        assert!(!bracket(text, 3));
        assert!(!bracket(text, 5));
        let range = "open\nstep 2ms\nexpect @r1.a > 4.6V\nexpect @r1.a < 5.4V\n";
        assert!(bracket(range, 3));
        assert!(bracket(range, 4));
    }

    /// `>= 36deg` with `<= 36deg` pins a value, a range of one point. `> 1V` with `< 1V` holds
    /// no reading, so each is one-sided.
    #[test]
    fn equal_bounds_bracket_only_when_both_take_the_bound() {
        let pinned = "open\nexpect @enc.angle >= 36deg\nexpect @enc.angle <= 36deg\n";
        assert!(bracket(pinned, 2));
        assert!(bracket(pinned, 3));
        let empty = "open\nexpect @r1.a > 1V\nexpect @r1.a < 1V\n";
        assert!(!bracket(empty, 2));
        let half = "open\nexpect @r1.a >= 1V\nexpect @r1.a < 1V\n";
        assert!(!bracket(half, 2));
    }
}
