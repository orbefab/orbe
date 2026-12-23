//! `scripts/install.sh` bounds its downloads, replaces an orbe that runs, says how to run the
//! binary it installed, and leaves the old orbe as it was when it cannot finish.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
fn downloads_time_out_and_retry() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.sh");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(
        "curl -fsSL --connect-timeout 15 --retry 3 --retry-delay 2 --speed-limit 1 --speed-time 30 -o /dev/null -w '%{url_effective}'"
    ));
    assert!(text.contains(
        "curl -fsSL --connect-timeout 15 --retry 3 --retry-delay 2 --speed-limit 1 --speed-time 30 -o \"$dest\" \"$url\""
    ));
    assert!(text.contains("wget -q --timeout=15 --tries=3 -O \"$dest\" \"$url\""));
    let last = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap();
    assert_eq!(last, "main \"$@\"");
}

/// An archive that holds a stand-in for orbe 0.0.0 with its checksum beside it, and the folder it
/// installs into.
#[cfg(unix)]
struct Release {
    archive: PathBuf,
    dest: PathBuf,
}

#[cfg(unix)]
impl Release {
    fn new(root: &Path) -> Release {
        Release::holding(root, "#!/bin/sh\necho 'orbe 0.0.0'\n")
    }

    /// An archive whose orbe is the script `orbe`, named as release 0.0.0 names it.
    fn holding(root: &Path, orbe: &str) -> Release {
        let staged = root.join("stage");
        fs::create_dir(&staged).unwrap();
        program(&staged.join("orbe"), orbe);
        fs::write(staged.join("THIRD_PARTY_LICENSES"), "new notices\n").unwrap();
        let target = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", arch) => format!("{arch}-apple-darwin"),
            (_, arch) => format!("{arch}-unknown-linux-gnu"),
        };
        let archive = root.join(format!("orbe-0.0.0-{target}.tar.gz"));
        let packed = Command::new("tar")
            .args([
                "-czf",
                archive.to_str().unwrap(),
                "-C",
                staged.to_str().unwrap(),
                "orbe",
                "THIRD_PARTY_LICENSES",
            ])
            .status()
            .unwrap();
        assert!(packed.success());
        let sum = Command::new("sha256sum").arg(&archive).output().unwrap();
        assert!(sum.status.success());
        let hex = String::from_utf8(sum.stdout).unwrap();
        let hex = hex.split_whitespace().next().unwrap();
        fs::write(format!("{}.sha256", archive.display()), format!("{hex}\n")).unwrap();
        let dest = root.join("dest");
        Release { archive, dest }
    }

    /// The script in `shell`, installing release 0.0.0 with `path` as PATH.
    fn command(&self, shell: &str, path: &str) -> Command {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.sh");
        let mut command = Command::new(shell);
        command
            .arg(&script)
            .args(["--version", "0.0.0", "--dir"])
            .arg(&self.dest)
            .env("PATH", path);
        command
    }

    /// What the script prints, installing with `path` as PATH.
    fn install(&self, path: &str) -> String {
        let output = self
            .command("sh", path)
            .arg("--tarball")
            .arg(&self.archive)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stdout}{stderr}");
        stdout
    }
}

/// The last line is the next command, which prints the core skill. Off PATH it runs the
/// installed binary, and on PATH it runs `orbe`.
#[cfg(unix)]
#[test]
fn the_next_command_names_the_binary_when_its_folder_is_not_on_path() {
    let root = tempfile::tempdir().unwrap();
    let release = Release::new(root.path());
    let stdout = release.install("/usr/bin:/bin");
    let abs = release.dest.canonicalize().unwrap();
    let next = format!("\"{}/orbe\" skills get core", abs.display());
    assert_eq!(stdout.lines().last(), Some(next.as_str()), "{stdout}");
    assert!(stdout.contains("is not on PATH"), "{stdout}");

    let stdout = release.install(&format!("{}:/usr/bin:/bin", abs.display()));
    assert_eq!(
        stdout.lines().last(),
        Some("orbe skills get core"),
        "{stdout}"
    );
    assert!(!stdout.contains("is not on PATH"), "{stdout}");
}

/// A relative `--dir` is the folder it installs into, whatever CDPATH holds.
#[cfg(unix)]
#[test]
fn the_next_command_names_a_relative_folder_with_cdpath_set() {
    let root = tempfile::tempdir().unwrap();
    let release = Release {
        dest: PathBuf::from("bin"),
        ..Release::new(root.path())
    };
    let elsewhere = root.path().join("elsewhere");
    fs::create_dir_all(elsewhere.join("bin")).unwrap();
    for shell in ["sh", "bash"] {
        let output = release
            .command(shell, "/usr/bin:/bin")
            .arg("--tarball")
            .arg(&release.archive)
            .env("CDPATH", &elsewhere)
            .current_dir(root.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{shell}: {stdout}");
        let abs = root.path().join("bin").canonicalize().unwrap();
        let next = format!("\"{}/orbe\" skills get core", abs.display());
        assert_eq!(
            stdout.lines().last(),
            Some(next.as_str()),
            "{shell}: {stdout}"
        );
    }
}

/// An open circuit keeps the old orbe running. Installing over it puts the new one in its place,
/// leaves the running one alone, and leaves no copy behind.
#[cfg(unix)]
#[test]
fn an_orbe_that_runs_is_replaced_and_runs_on() {
    let root = tempfile::tempdir().unwrap();
    let release = Release::new(root.path());
    fs::create_dir(&release.dest).unwrap();
    let orbe = release.dest.join("orbe");
    let sleep = ["/usr/bin/sleep", "/bin/sleep"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .unwrap();
    fs::copy(fs::canonicalize(sleep).unwrap(), &orbe).unwrap();
    // coreutils built as one program picks its command from its name.
    let mut running = {
        use std::os::unix::process::CommandExt;
        Command::new(&orbe).arg0("sleep").arg("60").spawn().unwrap()
    };

    release.install("/usr/bin:/bin");
    let still = running.try_wait().unwrap();
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(still.is_none(), "the running orbe ended: {still:?}");
    let version = Command::new(&orbe).arg("--version").output().unwrap();
    assert_eq!(version.stdout, b"orbe 0.0.0\n");
    let names: Vec<_> = fs::read_dir(&release.dest)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[cfg(unix)]
fn program(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A folder with an older orbe and its notices, and an empty temp folder.
#[cfg(unix)]
struct Old {
    dest: PathBuf,
    tmp: PathBuf,
}

#[cfg(unix)]
impl Old {
    fn new(root: &Path, release: &Release) -> Old {
        let old = Old {
            dest: release.dest.clone(),
            tmp: root.join("tmp"),
        };
        fs::create_dir(&old.dest).unwrap();
        fs::create_dir(&old.tmp).unwrap();
        program(&old.dest.join("orbe"), "#!/bin/sh\necho 'orbe 0.0.0-old'\n");
        fs::write(old.dest.join("THIRD_PARTY_LICENSES"), "old notices\n").unwrap();
        old
    }

    /// The old orbe runs, its notices are whole, and neither folder holds anything else.
    fn is_as_it_was(&self, case: &str) {
        let version = Command::new(self.dest.join("orbe")).output().unwrap();
        assert_eq!(version.stdout, b"orbe 0.0.0-old\n", "{case}");
        let notices = fs::read_to_string(self.dest.join("THIRD_PARTY_LICENSES")).unwrap();
        assert_eq!(notices, "old notices\n", "{case}");
        for (folder, count) in [(&self.dest, 2), (&self.tmp, 0)] {
            let names: Vec<_> = fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names.len(), count, "{case}: {names:?}");
        }
    }
}

/// Stopped while it downloads, while it copies orbe and while the new orbe says its version, the
/// script leaves nothing behind and ends with the status of the signal. The signal goes to the
/// whole group, as Ctrl+C does, or to the shell alone, which then does not wait for the download.
/// A shell cannot catch a signal its caller ignores, as `nohup` ignores HUP, so HUP is left out then.
#[cfg(unix)]
#[test]
fn a_stopped_install_leaves_the_old_orbe_and_nothing_else() {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    /// Whether `done` comes true within ten seconds.
    fn soon(mut done: impl FnMut() -> bool) -> bool {
        (0..2000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(5));
            done()
        })
    }

    let case = |shell: &str, step: &str, signal: &str, status: i32| {
        let name = format!("{shell}, {step}, {signal}");
        let root = tempfile::tempdir().unwrap();
        let mark = root.path().join("mark");
        let pause = format!("#!/bin/sh\n: >'{}'\nexec sleep 20\n", mark.display());
        let release = match step {
            "orbe" => Release::holding(root.path(), &pause),
            _ => Release::new(root.path()),
        };
        let old = Old::new(root.path(), &release);
        let bin = root.path().join("bin");
        fs::create_dir(&bin).unwrap();
        if step != "orbe" {
            // Part of a file, then a stall.
            program(
                &bin.join(step),
                &format!(
                    "#!/bin/sh\nwhile [ $# -gt 2 ] && [ \"$1\" != -o ]; do shift; done\necho part >\"$2\"\n{pause}"
                ),
            );
        }
        let mut running = release
            .command(shell, &format!("{}:/usr/bin:/bin", bin.display()))
            .arg("--base")
            .arg(format!("file://{}", root.path().display()))
            .env("TMPDIR", &old.tmp)
            .process_group(0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(soon(|| mark.exists()), "{name}: no pause");
        let (signal, to) = match signal.strip_suffix(" to the shell") {
            Some(signal) => (signal, running.id().to_string()),
            None => (signal, format!("-{}", running.id())),
        };
        let sent = Command::new("kill")
            .args(["-s", signal, "--", &to])
            .status()
            .unwrap();
        assert!(sent.success(), "{name}");
        let ended = soon(|| running.try_wait().unwrap().is_some());
        assert!(ended, "{name}: runs on");
        let output = running.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(status), "{name}: {stderr}");
        assert!(
            stderr.contains("stopped. The orbe you had in"),
            "{name}: {stderr}"
        );
        old.is_as_it_was(&name);
    };
    let ended = Command::new("sh").args(["-c", "kill -s HUP $$"]).status();
    let hup = !ended.unwrap().success();
    std::thread::scope(|scope| {
        for shell in ["sh", "bash"] {
            scope.spawn(move || {
                for step in ["curl", "cp", "orbe"] {
                    case(shell, step, "INT", 130);
                    case(shell, step, "TERM", 143);
                    if hup {
                        case(shell, step, "HUP", 129);
                    }
                }
                case(shell, "curl", "TERM to the shell", 143);
            });
        }
    });
}

/// The new orbe says the version asked for before it takes the old one's place.
#[cfg(unix)]
#[test]
fn an_orbe_that_does_not_run_or_is_another_version_is_not_installed() {
    for (orbe, says) in [
        ("#!/bin/sh\nexit 127\n", "does not run on this machine"),
        (
            "#!/bin/sh\necho 'orbe 0.0.1'\n",
            "holds 'orbe 0.0.1', and you asked for 0.0.0",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let release = Release::holding(root.path(), orbe);
        let old = Old::new(root.path(), &release);
        let output = release
            .command("sh", "/usr/bin:/bin")
            .arg("--tarball")
            .arg(&release.archive)
            .env("TMPDIR", &old.tmp)
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(says), "{stderr}");
        assert!(stderr.contains("The orbe you had in"), "{stderr}");
        old.is_as_it_was(says);
    }
}

/// A disk that fills up while the last file is copied leaves the old orbe and its notices.
#[cfg(unix)]
#[test]
fn a_disk_that_fills_up_leaves_the_old_orbe() {
    let root = tempfile::tempdir().unwrap();
    let release = Release::new(root.path());
    let old = Old::new(root.path(), &release);
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    program(
        &bin.join("cp"),
        "#!/bin/sh\ncase $1 in *LICENSES) echo part >\"$2\"; echo 'cp: No space left on device' >&2; exit 1 ;; esac\nexec /bin/cp \"$@\"\n",
    );
    let output = release
        .command("sh", &format!("{}:/usr/bin:/bin", bin.display()))
        .arg("--tarball")
        .arg(&release.archive)
        .env("TMPDIR", &old.tmp)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    old.is_as_it_was("full disk");
}

/// `| head` may end before the script prints its last lines. orbe is installed by then, and the
/// temp folder still goes.
#[cfg(unix)]
#[test]
fn output_closed_early_leaves_no_temp_folder() {
    use std::process::Stdio;
    for shell in ["sh", "bash"] {
        let root = tempfile::tempdir().unwrap();
        let release = Release::new(root.path());
        let tmp = root.path().join("tmp");
        fs::create_dir(&tmp).unwrap();
        let mut running = release
            .command(shell, "/usr/bin:/bin")
            .arg("--tarball")
            .arg(&release.archive)
            .env("TMPDIR", &tmp)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        drop(running.stdout.take());
        running.wait().unwrap();
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0, "{shell}");
        let version = Command::new(release.dest.join("orbe")).output().unwrap();
        assert_eq!(version.stdout, b"orbe 0.0.0\n", "{shell}");
    }
}
