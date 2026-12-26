//! The real `orbe` binary and the session processes it starts, each test in its own runtime
//! folder.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn new(output: Output) -> Run {
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {}", self.stdout))
    }

    pub fn ok(self) -> Run {
        assert_eq!(self.code, 0, "{}{}", self.stdout, self.stderr);
        self
    }
}

/// A private `XDG_RUNTIME_DIR`. Dropping it kills every session process that used it.
pub struct Runtime {
    pub dir: TempDir,
}

/// The file-URL template. Skill consoles set it; a session test does not fetch.
#[allow(dead_code)]
pub fn registry_template() -> String {
    crate::registry_env::template()
}

impl Runtime {
    pub fn new() -> Runtime {
        Runtime {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
        command
            .args(args)
            .current_dir(cwd)
            .env("XDG_RUNTIME_DIR", self.dir.path())
            // A folder with no page, so no reply ends with an address, whatever page is built in.
            .env("ORBE_VIEWER_DIR", self.dir.path())
            .env_remove("ORBE_SESSION")
            .env_remove("ORBE_TEST_IDLE_TIMEOUT")
            .env_remove("ORBE_TEST_LEFT_TIMEOUT")
            .env_remove("ORBE_TEST_LISTEN_WAIT")
            .env_remove("ORBE_TEST_STEP_BUDGET")
            .env_remove("ORBE_TEST_STEP_PROGRESS")
            .env_remove("ORBE_TEST_STOP")
            .env_remove("ORBE_TEST_HANG_AT")
            .env_remove("ORBE_TEST_STALL")
            .env_remove("ORBE_TEST_SLICE_WALL")
            .env_remove("ORBE_TEST_HANG_SLEEPS")
            .env_remove("ORBE_TEST_CPU_SHARE")
            .env_remove("ORBE_TEST_CPU_SHARE_FOR");
        crate::registry_env::apply_if(&mut command, args);
        command
    }

    pub fn orbe(&self, cwd: &Path, args: &[&str]) -> Run {
        Run::new(self.command(cwd, args).output().unwrap())
    }

    pub fn spawn(&self, cwd: &Path, args: &[&str]) -> Child {
        self.command(cwd, args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Spawns `args`, a command that keeps the session busy such as a long `step`, and returns
    /// it once the session has started on it. The session runs every command on its process's
    /// first thread, one at a time, and that thread goes on working a while after it answers.
    /// A command that reached the process can wait there, and a client that hangs up then
    /// cancels it before it runs. So this waits until the thread sleeps for the next command,
    /// spawns, and waits until the thread has worked [`STARTED`] since.
    pub fn spawn_started(&self, cwd: &Path, args: &[&str]) -> Child {
        let pid = self.daemon();
        // The first look has nothing to compare with, so each later one spans a poll. A thread
        // asleep with no processor time across a poll waits for its next command.
        let last = Cell::new((Duration::MAX, '?'));
        let waits = || {
            serving(pid).is_none_or(|now| {
                let waits = now == (last.get().0, 'S');
                last.set(now);
                waits
            })
        };
        wait_until("the session waits for a command", waits);
        let before = last.get().0;
        let child = self.spawn(cwd, args);
        last.set((Duration::MAX, '?'));
        wait_until("the session works 20 ms on the command", || {
            let Some((worked, _)) = serving(pid) else {
                return true;
            };
            if worked >= before + STARTED {
                return true;
            }
            assert!(
                worked == before || !waits(),
                "the command ended after {:?} of processor time, before the session worked {STARTED:?} on it",
                worked - before
            );
            false
        });
        child
    }

    pub fn sessions(&self) -> PathBuf {
        self.dir.path().join("orbe")
    }

    /// The folder of the session `name`. A name a person gave has `@` and its project's hash
    /// behind it there, once the session is there or beside another of its project.
    pub fn state(&self, name: &str) -> PathBuf {
        let folders = fs::read_dir(self.sessions())
            .into_iter()
            .flatten()
            .flatten();
        let names = folders.filter_map(|entry| entry.file_name().into_string().ok());
        let names: Vec<String> = names.collect();
        let at = format!("{name}@");
        let own = names.iter().find(|n| n.starts_with(&at)).cloned();
        let beside = || {
            names
                .iter()
                .find_map(|n| Some(at.clone() + n.split_once('@')?.1))
        };
        self.sessions()
            .join(own.or_else(beside).unwrap_or(name.to_string()))
    }

    /// Each session's name with `/sock`, without the project it counts in.
    pub fn sockets(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.sessions())
            .map(|entries| {
                entries
                    .filter_map(|entry| {
                        let entry = entry.ok()?;
                        let name = entry.file_name().into_string().ok()?;
                        let name = name.split('@').next()?;
                        entry
                            .path()
                            .join("sock")
                            .exists()
                            .then_some(format!("{name}/sock"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The pids of live session processes started with this runtime folder, or a folder in it.
    pub fn daemons(&self) -> Vec<u32> {
        let wanted = format!("XDG_RUNTIME_DIR={}", self.dir.path().display());
        let mine = |v: &[u8]| {
            v.strip_prefix(wanted.as_bytes())
                .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
        };
        fs::read_dir("/proc")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                let read = |file: &str| fs::read(format!("/proc/{pid}/{file}")).unwrap_or_default();
                let cmdline = read("cmdline");
                let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();
                args.get(1) == Some(&&b"daemon"[..])
                    && read("environ").split(|&b| b == 0).any(mine)
                    && !gone(*pid)
            })
            .collect()
    }

    /// `orbe daemon --session=<name>` started by hand, once it listens, with no scene open.
    pub fn listening(&self, cwd: &Path, name: &str, idle: Option<&str>) -> Child {
        let mut command = self.command(cwd, &["daemon", &format!("--session={name}")]);
        if let Some(idle) = idle {
            command.env("ORBE_TEST_IDLE_TIMEOUT", idle);
        }
        let child = command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let socket = format!("{name}/sock");
        wait_until("the process listens", || self.sockets().contains(&socket));
        child
    }

    pub fn daemon(&self) -> u32 {
        match self.daemons().as_slice() {
            [pid] => *pid,
            pids => panic!("expected one session process, found {pids:?}"),
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        for pid in self.daemons() {
            kill("-KILL", pid);
        }
    }
}

pub fn kill(signal: &str, pid: u32) {
    Command::new("kill")
        .args([signal, &pid.to_string()])
        .status()
        .unwrap();
}

/// Dead, or a zombie its parent has not reaped. A killed process's first thread can be a
/// zombie while its other threads still hold its sockets open, so those must be gone too.
pub fn gone(pid: u32) -> bool {
    let zombie = fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
        stat.rsplit(") ").next().is_some_and(|s| s.starts_with('Z'))
    });
    let threads = fs::read_dir(format!("/proc/{pid}/task")).map_or(0, Iterator::count);
    zombie && threads <= 1
}

/// Waits until `pid` has been scheduled, so a step has entered the process.
pub fn wait_scheduled(pid: u32) {
    let utime = || {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let rest = stat.split_once(") ").map(|(_, rest)| rest).unwrap_or("");
        rest.split_whitespace()
            .nth(11)
            .and_then(|field| field.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let start = utime();
    wait_until("the process runs", || gone(pid) || utime() > start);
}

/// The processor time the session's first thread works on a command before
/// [`Runtime::spawn_started`] takes it as started.
const STARTED: Duration = Duration::from_millis(20);

/// The processor time the first thread of `pid` has worked, and its state, `S` while it
/// sleeps, or `None` once the process is gone. A live thread whose `schedstat` cannot be read,
/// as on a kernel built without `CONFIG_SCHED_INFO`, stops the test, since its time would read 0.
fn serving(pid: u32) -> Option<(Duration, char)> {
    let task = format!("/proc/{pid}/task/{pid}");
    let stat = fs::read_to_string(format!("{task}/stat")).ok()?;
    let state = stat
        .rsplit(") ")
        .next()
        .and_then(|rest| rest.chars().next());
    let ns = fs::read_to_string(format!("{task}/schedstat"))
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse().ok());
    if gone(pid) {
        return None;
    }
    let ns = ns.unwrap_or_else(|| {
        panic!("cannot read the processor time in {task}/schedstat, which needs a kernel with CONFIG_SCHED_INFO")
    });
    Some((Duration::from_nanos(ns), state.unwrap_or('?')))
}

pub fn wait_until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting until {what}");
}

pub fn kill_daemon(runtime: &Runtime) {
    let pid = runtime.daemon();
    kill("-KILL", pid);
    wait_until("the session process is dead", || gone(pid));
}
