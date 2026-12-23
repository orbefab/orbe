//! `scripts/install.sh` bounds its downloads, replaces an orbe that runs, and says how to run the
//! binary it installed.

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
        use std::os::unix::fs::PermissionsExt;
        let staged = root.join("stage");
        fs::create_dir(&staged).unwrap();
        let binary = staged.join("orbe");
        fs::write(&binary, "#!/bin/sh\necho 'orbe 0.0.0'\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        let archive = root.join("orbe.tar.gz");
        let packed = Command::new("tar")
            .args([
                "-czf",
                archive.to_str().unwrap(),
                "-C",
                staged.to_str().unwrap(),
                "orbe",
            ])
            .status()
            .unwrap();
        assert!(packed.success());
        let sum = Command::new("sha256sum").arg(&archive).output().unwrap();
        assert!(sum.status.success());
        let hex = String::from_utf8(sum.stdout).unwrap();
        let hex = hex.split_whitespace().next().unwrap();
        fs::write(root.join("orbe.tar.gz.sha256"), format!("{hex}\n")).unwrap();
        let dest = root.join("dest");
        Release { archive, dest }
    }

    /// What the script prints, installing with `path` as PATH.
    fn install(&self, path: &str) -> String {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.sh");
        let output = Command::new("sh")
            .arg(&script)
            .args([
                "--tarball",
                self.archive.to_str().unwrap(),
                "--dir",
                self.dest.to_str().unwrap(),
                "--version",
                "0.0.0",
            ])
            .env("PATH", path)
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
    assert_eq!(names, ["orbe"]);
}
