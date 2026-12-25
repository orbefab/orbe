//! Where a session's process listens: the session's name, and the private folder that holds
//! one socket per session.

use std::fmt;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// 1 to 64 ASCII letters, digits, `.`, `_` and `-`, starting with a letter or digit, so it is
/// one file name and never reads as a flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    name: String,
    /// The short hash of the project folder a name a person gave counts in. A name orbe made
    /// has none, and neither has one from an orbe before 1.1, whose names every project shared.
    project: Option<String>,
}

impl Name {
    pub fn parse(text: &str) -> Result<Name, String> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        let starts = text.starts_with(|c: char| c.is_ascii_alphanumeric());
        if !starts || text.len() > 64 || !text.chars().all(allowed) {
            return Err(format!(
                "`{text}` is not a session name; use 1 to 64 letters, digits, `.`, `_` and `-`, starting with a letter or digit"
            ));
        }
        Ok(Name {
            name: text.to_string(),
            project: None,
        })
    }

    /// The project folder [`project_folder`] finds above `cwd`: its folder name and a short
    /// hash of its path. `scene` is the scene `open` names, as written from `cwd`. A scene that
    /// is not the folder's own `scene.jsonc` gets a session of its own, so two scenes in one
    /// project keep separate sessions: the folder's name, the scene's, and a short hash of
    /// both paths.
    pub fn default_for(cwd: &Path, scene: Option<&Path>) -> Name {
        let folder = project_folder(cwd);
        let mut stem = name_part(folder.file_name(), 48);
        if stem.is_empty() {
            stem = "orbe".into();
        }
        let mut hashed = folder.as_os_str().as_encoded_bytes().to_vec();
        if let Some(scene) = scene.and_then(|scene| other_scene(folder, cwd, scene)) {
            let named = match scene.file_stem() {
                Some(own) if own != "scene" => Some(own),
                _ => scene.parent().and_then(Path::file_name),
            };
            let named = name_part(named, 16);
            stem = name_part(Some(std::ffi::OsStr::new(&stem)), 32);
            if !named.is_empty() {
                stem = format!("{stem}-{named}");
            }
            hashed.push(b'\n');
            hashed.extend_from_slice(scene.as_os_str().as_encoded_bytes());
        }
        Name {
            name: format!("{stem}-{}", short_hash(&hashed)),
            project: None,
        }
    }

    /// The name as its session's folder in [`Place`] has it, such as `hand@1a2b3c4d`.
    pub fn of_state(text: &str) -> Result<Name, String> {
        let (name, project) = text.split_once('@').unwrap_or((text, ""));
        let project = (!project.is_empty()).then(|| project.to_string());
        Name::parse(name).map(|name| Name { project, ..name })
    }

    pub fn state(&self) -> String {
        match &self.project {
            Some(project) => format!("{}@{project}", self.name),
            None => self.name.clone(),
        }
    }

    /// The name as it counts in the project at `folder`.
    fn within(&self, folder: &Path) -> Name {
        Name {
            name: self.name.clone(),
            project: Some(short_hash(folder.as_os_str().as_encoded_bytes())),
        }
    }

    /// For a name a person gave, whether it is of the project at `folder`.
    pub fn is_of(&self, folder: &Path) -> Option<bool> {
        self.project.as_ref()?;
        Some(*self == self.within(folder))
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

fn short_hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// A file or folder name as a session name's part: at most `most` letters, digits, `_` and
/// `-`, with each other character a `-`, and no leading character that is not a letter or a
/// digit.
fn name_part(name: Option<&std::ffi::OsStr>, most: usize) -> String {
    let name = name
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(most)
        .collect()
}

/// `scene`, written from `cwd`, with every link resolved, when it is not `folder`'s own
/// `scene.jsonc`. A scene that is not there yet is taken as written.
fn other_scene(folder: &Path, cwd: &Path, scene: &Path) -> Option<PathBuf> {
    let full = cwd.join(scene);
    let full = full.canonicalize().unwrap_or(full);
    let own = folder.join("scene.jsonc");
    let own = own.canonicalize().unwrap_or(own);
    (full != own).then_some(full)
}

/// The project folder above `cwd`: the nearest one with orbe.jsonc, else the nearest with
/// scene.jsonc, else the git worktree root, else `cwd`.
pub fn project_folder(cwd: &Path) -> &Path {
    let above = |marker: fn(&Path) -> bool| cwd.ancestors().find(|dir| marker(dir));
    above(|dir| dir.join(orbe_scene::PROJECT_FILE).is_file())
        .or_else(|| above(|dir| dir.join("scene.jsonc").is_file()))
        .or_else(|| above(|dir| dir.join(".git").exists()))
        .unwrap_or(cwd)
}

/// The folder of this user's sessions: `$XDG_RUNTIME_DIR/orbe`, else `/tmp/orbe-<uid>`.
/// `/tmp` keeps the socket path under the system's limit on macOS, where the default
/// temporary folder is already long. The folder is the user's own, mode 0700.
#[derive(Clone)]
pub struct Place {
    dir: PathBuf,
}

impl Place {
    /// Finds the folder, creating what is missing. A refusal is its message and hint.
    pub fn find() -> Result<Place, (String, String)> {
        let dir = match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
            Some(runtime) if runtime.is_absolute() => runtime.join("orbe"),
            _ => PathBuf::from(format!("/tmp/orbe-{}", rustix::process::getuid().as_raw())),
        };
        private(&dir)?;
        Ok(Place { dir })
    }

    /// The session `name`, as a person gave it in the folder `cwd`, reaches: the one of that
    /// name in the project there. A session orbe named, or one an orbe before 1.1 started, has
    /// a folder with no project's hash, and its name reaches it from anywhere while it runs.
    /// When it does not run, the name is still orbe's own where orbe gives it to the project,
    /// to `opening`, the scene `open` names, or to the scene a crashed session left.
    pub fn given(&self, name: Name, cwd: &Path, opening: Option<&str>) -> Name {
        let own = name.within(project_folder(cwd));
        let left = || fs::read_to_string(self.scene(&name)).ok();
        let scene = opening.map(String::from).or_else(left);
        let scene = scene.as_deref().map(|scene| Path::new(scene.trim_end()));
        let orbes = |scene: Option<&Path>| Name::default_for(cwd, scene) == name;
        if !self.runs(&own) && (self.runs(&name) || orbes(None) || orbes(scene)) {
            return name;
        }
        own
    }

    pub fn runs(&self, name: &Name) -> bool {
        self.read_pid(name).is_some_and(pid_alive)
    }

    /// `<runtime>/orbe/<name>/`, the session's pid, socket, log and crash files.
    pub fn state(&self, name: &Name) -> PathBuf {
        self.dir.join(name.state())
    }

    /// Creates the session's folder, after refusing a socket path the system cannot bind.
    /// A refusal is its message and hint.
    pub fn ensure(&self, name: &Name) -> Result<PathBuf, (String, String)> {
        let _ = self.socket(name)?;
        let state = self.state(name);
        private(&state)?;
        Ok(state)
    }

    /// The session's socket path, refused when it is longer than the system can bind.
    pub fn socket(&self, name: &Name) -> Result<PathBuf, (String, String)> {
        let socket = self.state(name).join("sock");
        let length = socket.as_os_str().len();
        if length > SOCKET_PATH {
            return Err((
                format!(
                    "the socket path {} is {length} bytes, and the system takes at most {SOCKET_PATH}",
                    socket.display()
                ),
                "use a shorter `--session` name, or set XDG_RUNTIME_DIR to a shorter folder".into(),
            ));
        }
        Ok(socket)
    }

    pub fn pid(&self, name: &Name) -> PathBuf {
        self.state(name).join("pid")
    }

    /// What the session's process writes to stderr.
    pub fn log(&self, name: &Name) -> PathBuf {
        self.state(name).join("log")
    }

    /// The orbe version that started the session, one line, written when that process binds.
    pub fn version(&self, name: &Name) -> PathBuf {
        self.state(name).join("version")
    }

    /// The real path of the scene the session has open, one line, written when it opens one.
    /// `close --all` reads it to close only the sessions of its own project.
    pub fn scene(&self, name: &Name) -> PathBuf {
        self.state(name).join("scene")
    }

    /// The project folder the session's name counts in, one line, written with `scene`.
    pub fn project(&self, name: &Name) -> PathBuf {
        self.state(name).join("project")
    }

    /// What [`Self::project`] holds, for a name a person gave.
    pub fn project_of(&self, name: &Name) -> Option<String> {
        name.project.as_ref()?;
        let text = fs::read_to_string(self.project(name)).ok()?;
        Some(text.trim_end_matches('\n').to_string())
    }

    /// Held for as long as the session's process runs, so a second start leaves it alone.
    pub fn lock(&self, name: &Name) -> PathBuf {
        self.state(name).join("lock")
    }

    /// `<pid>.crashed`, the output of a session that ended without closing.
    pub fn crashed(&self, name: &Name, pid: u32) -> PathBuf {
        self.state(name).join(format!("{pid}.crashed"))
    }

    /// Every session that still has a socket or a pid file, sorted.
    pub fn names(&self) -> io::Result<Vec<Name>> {
        let mut names: Vec<Name> = fs::read_dir(&self.dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file = entry.file_name();
                let name = Name::of_state(file.to_str()?).ok()?;
                let state = entry.path();
                (state.join("sock").exists() || state.join("pid").exists()).then_some(name)
            })
            .collect();
        names.sort_by_key(Name::state);
        Ok(names)
    }

    /// The pid in the pid file, when it is one number.
    pub fn read_pid(&self, name: &Name) -> Option<u32> {
        let text = fs::read_to_string(self.pid(name)).ok()?;
        text.trim().parse().ok()
    }
}

/// The process exists and has not ended. A zombie has ended; its parent has not reaped it
/// yet. A first thread that is a zombie while the process's other threads still exit has not:
/// they hold its files open. A client that sees the socket close must still keep the crash
/// log. A child of this process that has ended is reaped here, which needs no `/proc`, so it
/// reads as dead on macOS too. A pid this user cannot signal belongs to another user, so it is
/// not a session.
pub(crate) fn pid_alive(pid: u32) -> bool {
    let Some(raw) = rustix::process::Pid::from_raw(pid as i32) else {
        return false;
    };
    if let Ok(Some(_)) = rustix::process::waitpid(Some(raw), rustix::process::WaitOptions::NOHANG) {
        return false;
    }
    if rustix::process::test_kill_process(raw).is_err() {
        return false;
    }
    match state(pid) {
        Some('Z' | 'X') => threads(pid) > 1,
        Some(_) => true,
        // On Linux the entry is gone only when the process was reaped after `kill` saw it.
        None => !cfg!(target_os = "linux"),
    }
}

/// The threads `/proc/<pid>/task` lists, the first one's zombie among them.
fn threads(pid: u32) -> usize {
    fs::read_dir(format!("/proc/{pid}/task")).map_or(0, Iterator::count)
}

/// The state letter in `/proc/<pid>/stat`, such as `R` or `Z`.
fn state(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

pub(super) fn holds_output(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// The longest socket path: `sun_path`, less its closing NUL.
#[cfg(target_os = "linux")]
const SOCKET_PATH: usize = 107;
#[cfg(not(target_os = "linux"))]
const SOCKET_PATH: usize = 103;

/// Creates `dir` with mode 0700, or checks that the one there is a folder, not a symlink, that
/// the user owns and only the user can open. Inside a sticky temp folder no other user can
/// then rename or replace it.
fn private(dir: &Path) -> Result<(), (String, String)> {
    let shown = dir.display();
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err((
                format!("cannot create the session folder {shown}: {error}"),
                "set XDG_RUNTIME_DIR to a folder you own".into(),
            ));
        }
    }
    let meta = fs::symlink_metadata(dir).map_err(|error| {
        (
            format!("cannot read the session folder {shown}: {error}"),
            "set XDG_RUNTIME_DIR to a folder you own".to_string(),
        )
    })?;
    let uid = rustix::process::getuid().as_raw();
    if meta.is_symlink() {
        return Err((
            format!("the session folder {shown} is a symlink, not a folder"),
            format!("remove it with `rm {shown}`, or set XDG_RUNTIME_DIR to a folder you own"),
        ));
    }
    if !meta.is_dir() {
        return Err((
            format!("the session folder {shown} is not a folder"),
            format!("remove {shown}, or set XDG_RUNTIME_DIR to a folder you own"),
        ));
    }
    if meta.uid() != uid {
        return Err((
            format!(
                "the session folder {shown} is owned by another user (uid {}), not you (uid {uid})",
                meta.uid()
            ),
            "set XDG_RUNTIME_DIR to a folder you own".into(),
        ));
    }
    if meta.mode() & 0o777 != 0o700 {
        return Err((
            format!(
                "the session folder {shown} has mode {:o}, so other users can reach its sockets",
                meta.mode() & 0o777
            ),
            format!("run `chmod 700 {shown}`"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

    use super::*;

    /// A child of this process that has ended is reaped, so it reads as dead with no `/proc`.
    #[test]
    fn an_ended_child_is_reaped_and_reads_as_dead() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = Pid::from_raw(child.id() as i32).unwrap();
        // Blocks until the child ends, and leaves it a zombie for `pid_alive` to find.
        waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        )
        .unwrap();
        assert!(!pid_alive(child.id()), "the ended child reads as alive");
        assert!(child.try_wait().is_err(), "the child was not reaped");
    }

    /// A pid file left from before a reboot can name another user's process, such as pid 1.
    #[test]
    fn another_users_process_reads_as_dead() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        assert!(!pid_alive(1), "pid 1 reads as a session of this user");
    }
}
