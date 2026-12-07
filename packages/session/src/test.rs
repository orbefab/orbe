//! `orbe test`: each test file is a transcript of live commands, run in a fresh session and
//! stopped at its first failed line.

use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use orbe_scene::Files;

use crate::command::{Command, Step};
use crate::duration::Duration as Simulated;
use crate::live::{Live, StepTimeoutHint, TEST_STEP_BUDGET};
use crate::reply::{Code, Data, Error, Reply};

/// Progress of a running `step` line inside a test file.
#[derive(Clone, Copy, Debug)]
pub struct StepUpdate<'a> {
    pub line: usize,
    pub text: &'a str,
    pub t_ps: u64,
    pub end_ps: u64,
    pub elapsed: Duration,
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
}

impl Report {
    pub fn passed(&self) -> bool {
        self.refused.is_none() && self.failure().is_none()
    }

    /// The scene the test last opened, when it opened one.
    pub fn scene(&self) -> Option<&str> {
        self.scenes.last().map(String::as_str)
    }

    pub fn failure(&self) -> Option<&Line> {
        self.lines.last().filter(|line| !line.reply.ok())
    }

    /// `orbe check`'s exit codes: 0 when it passed, 1 for a failed check or any other refusal
    /// at run time, 2 for a malformed line or file, 3 for an io error.
    pub fn exit(&self) -> u8 {
        self.refused
            .as_ref()
            .or_else(|| self.failure().map(|line| &line.reply))
            .map_or(0, Reply::exit)
    }
}

/// Runs a test file's text on a scene in `files` with the default [`TEST_STEP_BUDGET`] wall-time
/// limit per `step`. Paths in it start from `root`, the project folder above `tests/`.
pub fn run(files: Files, file: &Path, text: &str, root: &Path) -> Report {
    run_with(files, file, text, root, TEST_STEP_BUDGET, &mut |_| {})
}

/// Runs a test file's text on a scene in `files`, holding each `step` to `step_budget` of wall
/// time and calling `on_step` after each slice of a `step`. Paths in it start from `root`, the
/// project folder above `tests/`.
pub fn run_with(
    files: Files,
    file: &Path,
    text: &str,
    root: &Path,
    step_budget: Duration,
    on_step: &mut dyn FnMut(StepUpdate<'_>),
) -> Report {
    let mut live = Live::new(file.display().to_string(), files.clone());
    let mut scenes = Vec::new();
    let mut lines = Vec::new();
    let mut checked = false;
    let parsed: Vec<_> = text
        .lines()
        .map(|line| Command::parse(line, root).and_then(|c| own_scene(&files, c, root)))
        .collect();
    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line_text = line.trim();
        let reply = match parsed[index].clone() {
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
                live.run_with_budget(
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
                        });
                        ControlFlow::Continue(())
                    },
                )
            }
            Err(reason) => live.refuse(Error::new(Code::Usage, reason, "")),
        };
        if let Data::Opened { scene, .. } = &reply.data {
            scenes.retain(|seen| seen != scene);
            scenes.push(scene.clone());
        }
        let ok = reply.ok();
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

/// The project `path` is in, or is, as a path from the root: the nearest folder from `path` up
/// that [`orbe_scene::is_project`] finds is one. A folder that is one only through a link that
/// leads out of a project above it is refused, so a link in one project never makes another
/// the project. `named` is the path as given, for the refusal.
pub fn project_of<'p>(
    path: &'p Path,
    named: &Path,
) -> Result<Option<&'p Path>, (String, String)> {
    let files = Files::disk();
    let mut projects = path
        .ancestors()
        .filter(|dir| orbe_scene::is_project(&files, dir));
    let Some(project) = projects.next() else {
        return Ok(None);
    };
    for outer in projects {
        if matches!(files.reach_inside(project, outer), Ok(None)) {
            return Err(leads_out(named));
        }
    }
    Ok(Some(project))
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

/// Finds a test file's project from `named`, the path as given, and `cwd`, the working folder,
/// resolved: the nearest folder above the named path that holds `scene.jsonc` or a `parts/`
/// folder, as [`project_of`] finds one. The file must sit under that folder's `tests/`, as
/// each is reached inside the project, so a `tests/` that is a link to a folder in the project
/// is its target, and one that leads out of the project holds no test. A refusal is its
/// message and hint.
pub fn locate(named: &Path, cwd: &Path) -> Result<Located, (String, String)> {
    let path = lexical(&cwd.join(named));
    let at = format!("its path is {}; ", path.display());
    let above = path.parent().unwrap_or(&path);
    let Some(project) = project_of(above, named)? else {
        return Err((
            format!("{} is in no orbe project", named.display()),
            format!(
                "{at}no folder above it holds scene.jsonc or parts/; put it in the project's tests/ folder, beside scene.jsonc"
            ),
        ));
    };
    let root = shown(project, cwd);
    let files = Files::disk();
    let folder = |dir: &Path| match files.reach_inside(dir, project) {
        Ok(Some((orbe_scene::Kind::Dir, real))) => Some(real),
        _ => None,
    };
    let holder = path.parent().unwrap_or(project);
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
                "{at}its project is {}, the nearest folder above it with scene.jsonc or parts/; put the file in {}/",
                named_root.display(),
                root.join("tests").display()
            ),
        ));
    }
    Ok(Located {
        file: shown(&path, cwd),
        rel: path.strip_prefix(project).unwrap_or(&path).to_path_buf(),
        root,
    })
}

/// `path` with each `.` dropped and each `..` applied to the name before it.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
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
