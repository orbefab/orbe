//! A project folder someone else made, such as a cloned repository, read by every command.
//! Each case was a crash, a hang, a raw escape on the terminal, or a file removed outside the
//! project.

#[path = "registry_env.rs"]
mod registry_env;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Runs orbe in `dir`, killing it after `limit`. The exit code is `None` when it was killed
/// or ended on a signal, such as the abort a stack overflow raises.
fn run_within(dir: &Path, args: &[&str], limit: Duration) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    command.args(args);
    run_command(command, dir, limit)
}

/// [`run_within`], with the run's memory held to 2 GiB where the shell can set that, so a read
/// that never ends fails the test at once instead of filling the memory.
fn run_capped(dir: &Path, args: &[&str], limit: Duration) -> (Option<i32>, String, String) {
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "ulimit -v 2097152 2>/dev/null; exec \"$0\" \"$@\"",
            env!("CARGO_BIN_EXE_orbe"),
        ])
        .args(args);
    run_command(command, dir, limit)
}

/// Runs `command` in `dir` against the test registry, as [`run_within`] says.
#[expect(
    clippy::disallowed_methods,
    reason = "the clock bounds a run that hung"
)]
fn run_command(mut command: Command, dir: &Path, limit: Duration) -> (Option<i32>, String, String) {
    registry_env::apply(&mut command);
    let mut child = command
        .current_dir(dir)
        .env("XDG_CACHE_HOME", dir.join(".cache"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > limit {
            child.kill().unwrap();
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A part file for `id` that places each of `children` once, by the `type` given.
fn part(id: &str, children: &[String]) -> String {
    let parts: Vec<String> = children
        .iter()
        .enumerate()
        .map(|(i, ty)| format!("\"c{i}\": {{ \"type\": \"{ty}\" }}"))
        .collect();
    format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": [1] }} }}\n",
        parts.join(", ")
    )
}

/// A scene that places each of `types` once.
fn scene(types: &[String]) -> String {
    let parts: Vec<String> = types
        .iter()
        .enumerate()
        .map(|(i, ty)| format!("\"x{i}\": {{ \"type\": \"{ty}\" }}"))
        .collect();
    format!(
        "{{ \"format\": 4, \"parts\": {{ {} }} }}\n",
        parts.join(", ")
    )
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A chain of 6000 parts on disk, each placing the next by id from the project's `parts/`.
/// The scene reader read each part, then the parts it placed, before it walked how deep they
/// went, so `orbe check` ran out of stack and aborted. It now reads no part more than 17 levels
/// down and refuses the chain at the scene's place.
#[test]
fn a_chain_of_parts_deeper_than_the_stack_is_refused_without_a_crash() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let deep = 6000;
    for i in 0..deep {
        write(
            &root.join(format!("parts/p{i}/part.jsonc")),
            &part(&format!("p{i}"), &[format!("p{}", i + 1)]),
        );
    }
    write(
        &root.join(format!("parts/p{deep}/part.jsonc")),
        &part(&format!("p{deep}"), &[]),
    );
    write(&root.join("scene.jsonc"), &scene(&["p0".into()]));
    for command in ["check", "lint", "nets"] {
        let (code, stdout, stderr) = run_within(root, &[command], Duration::from_secs(60));
        assert_eq!(code, Some(1), "{command}: {stdout}{stderr}");
        assert!(
            stdout.contains("`p0` holds parts more than 16 levels down"),
            "{command}: {stdout}{stderr}"
        );
    }
}

/// A part holds 910 parts, inside the limit a part has. The scene names it by path, it places
/// `m` by id from the project's `parts/`, `m` places `@orbefab/n` from its own `parts/`, and
/// `n` places a leaf by id from its own `parts/`. The scene places it 1000 times. The walk
/// counted each part the scene placed on its own, never the scene as a whole, so `orbe check`
/// built 911,000 parts and ran until killed. The whole scene is counted now.
#[test]
fn a_scene_that_places_a_large_part_many_times_is_refused_at_once() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    write(
        &root.join("kit/host.jsonc"),
        &part("host", &vec!["m".into(); 10]),
    );
    let m = root.join("parts/m");
    write(
        &m.join("part.jsonc"),
        &part("m", &vec!["@orbefab/n".into(); 10]),
    );
    let n = m.join("parts/@orbefab/n");
    write(&n.join("part.jsonc"), &part("n", &vec!["leaf".into(); 8]));
    write(&n.join("parts/leaf/part.jsonc"), &part("leaf", &[]));
    write(
        &root.join("scene.jsonc"),
        &scene(&vec!["./kit/host.jsonc".into(); 1000]),
    );
    for command in ["check", "lint", "nets"] {
        let (code, stdout, stderr) = run_within(root, &[command], Duration::from_secs(60));
        assert_eq!(code, Some(1), "{command}: {stdout}{stderr}");
        assert!(
            stdout.contains(
                "the scene holds more than 10000 parts at any depth, and a scene holds at most 10000"
            ),
            "{command}: {stdout}{stderr}"
        );
    }
    // One of it holds 10 + 100 + 800 parts, under the limit, and is not refused for it.
    write(
        &root.join("scene.jsonc"),
        &scene(&["./kit/host.jsonc".into()]),
    );
    let (_, stdout, stderr) = run_within(root, &["check"], Duration::from_secs(60));
    assert!(!stdout.contains("holds"), "{stdout}{stderr}");
    assert!(!stdout.contains("missing"), "{stdout}{stderr}");
}

/// Text a project wrote reached the terminal raw from every command but `orbe add`, `part`,
/// `search` and `blocks`: an escape that recolours it, or a right-to-left override that shows
/// a line reordered. Every command prints through one place now, which escapes them.
#[test]
fn no_command_prints_a_control_or_format_character_a_project_wrote() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let hostile = "\\u001b[31mred\\u202eevil";
    write(
        &root.join("scene.jsonc"),
        &format!("{{ \"format\": 4, \"parts\": {{ \"r1\": {{ \"type\": \"{hostile}\" }} }} }}\n"),
    );
    write(
        &root.join("tests/a.test"),
        "open\nexpect @\u{1b}[31mled\u{202e} off\n",
    );
    write(&root.join("tests/b.test"), "bogus\u{1b}[31m\u{202e}\n");
    // A registry source whose part folder is named with the same characters.
    let src = root.join("src");
    write(
        &src.join("registry.jsonc"),
        "{ \"format\": 1, \"name\": \"@x\" }\n",
    );
    write(
        &src.join("parts/a\u{1b}[31mb\u{202e}/part.jsonc"),
        &part("ab", &[]),
    );
    let runs: [&[&str]; 9] = [
        &["check"],
        &["lint"],
        &["nets"],
        &["test", "tests/a.test"],
        &["test", "--verbose", "tests/a.test"],
        &["test", "tests/b.test"],
        &["registry", "build", "src", "out"],
        &["open", "scene.jsonc"],
        &["check", "--json"],
    ];
    for args in runs {
        let (code, stdout, stderr) = run_within(root, args, Duration::from_secs(60));
        let _ = run_within(root, &["close"], Duration::from_secs(60));
        assert_ne!(code, Some(0), "{args:?}: {stdout}{stderr}");
        for c in ['\u{1b}', '\u{202e}'] {
            assert!(
                !stdout.contains(c) && !stderr.contains(c),
                "{args:?} printed {c:?}: {stdout}{stderr}"
            );
        }
    }
}

/// `orbe add` cleared what an earlier install left in `parts/` before it checked that
/// `parts/` was a link, so a project whose `parts` led elsewhere had that folder's `.add-*`
/// entries removed. A linked `parts/` is refused before anything is read or removed.
#[test]
fn orbe_add_removes_nothing_through_a_linked_parts_folder() {
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join(".add-keep");
    write(&victim.join("file.txt"), "kept\n");
    let project = tempfile::tempdir().unwrap();
    write(&project.path().join("scene.jsonc"), "{}\n");
    symlink(outside.path(), project.path().join("parts")).unwrap();
    let (code, stdout, stderr) =
        run_within(project.path(), &["add", "led-5mm"], Duration::from_secs(60));
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(stderr.contains("is a link"), "{stderr}");
    assert!(victim.join("file.txt").is_file());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
}

/// Makes a pipe at `path`. Reading one waits for a writer that never comes.
fn mkfifo(path: &Path) {
    assert!(
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

/// Each file in the project's `led-5mm` part, the `nano-board`'s firmware file, or a registry
/// source, made a pipe or a link to `/dev/zero`. A read of a pipe waited for a writer for good,
/// so `orbe check`, `lint`, `add` and `registry build` hung, and a read of `/dev/zero` never
/// ended and filled the memory. Every command now reads only files, never through a link to
/// one outside the project, and opens none in a way that waits.
#[test]
fn no_command_waits_on_a_pipe_or_reads_a_device_a_project_holds() {
    let base = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = run_within(
        base.path(),
        &["add", "led-5mm", "nano-board"],
        Duration::from_secs(60),
    );
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    write(
        &base.path().join("scene.jsonc"),
        "{ \"format\": 4, \"parts\": { \"led\": { \"type\": \"led-5mm\" }, \"b\": { \"type\": \"nano-board\", \"firmware\": \"fw.hex\" } } }\n",
    );
    let led = Path::new("parts/led-5mm");
    for rel in [
        led.join("part.jsonc"),
        led.join("led-5mm.glb"),
        led.join("led-5mm.anchors.json"),
        "fw.hex".into(),
    ] {
        for kind in ["pipe", "/dev/zero"] {
            let project = tempfile::tempdir().unwrap();
            copy_tree(base.path(), project.path());
            let at = project.path().join(&rel);
            let _ = fs::remove_file(&at);
            if kind == "pipe" {
                mkfifo(&at);
            } else {
                symlink("/dev/zero", &at).unwrap();
            }
            let mut runs: Vec<&[&str]> = vec![&["check"], &["lint"], &["nets"]];
            if rel.starts_with(led) {
                runs.push(&["add", "led-5mm"]);
            }
            for args in runs {
                let (code, stdout, stderr) =
                    run_capped(project.path(), args, Duration::from_secs(30));
                assert!(
                    code.is_some(),
                    "{} as {kind}, {args:?} did not end: {stdout}{stderr}",
                    rel.display()
                );
            }
        }
    }

    let src = base.path().join("src");
    write(
        &src.join("registry.jsonc"),
        "{ \"format\": 1, \"name\": \"@x\" }\n",
    );
    write(&src.join("parts/p0/part.jsonc"), &part("p0", &[]));
    for rel in ["registry.jsonc", "parts/p0/pipe"] {
        let tree = tempfile::tempdir().unwrap();
        copy_tree(&src, &tree.path().join("src"));
        let at = tree.path().join("src").join(rel);
        let _ = fs::remove_file(&at);
        mkfifo(&at);
        let (code, stdout, stderr) = run_within(
            tree.path(),
            &["registry", "build", "src", "out"],
            Duration::from_secs(30),
        );
        assert!(
            code.is_some_and(|code| code != 0),
            "{rel}: {stdout}{stderr}"
        );
        assert!(stderr.contains("is not a file"), "{rel}: {stderr}");
    }
}

/// Copies the folder `from` to `to`, links as links.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// `orbe check` read a part file by id through any link, so a `part.jsonc`, a part's folder or
/// `parts/` that was a link out of the project read a file there, and a scene that was a link
/// read the file it led to. A finding then quoted that file's text. A project reads only inside
/// its folder now, and nothing outside it is read or printed.
#[test]
fn no_command_reads_a_file_outside_the_project_through_a_link() {
    let secret = "123SECRET_LEAK_TOKEN";
    for linked in ["parts/p0/part.jsonc", "parts/p0", "parts", "scene.jsonc"] {
        let outer = tempfile::tempdir().unwrap();
        let away = outer.path().join("away");
        write(&away.join("secret.txt"), &format!("{secret}\n"));
        write(&away.join("parts/p0/part.jsonc"), &format!("{secret}\n"));
        let root = outer.path().join("project");
        write(&root.join("scene.jsonc"), &scene(&["p0".into()]));
        write(&root.join("parts/p0/part.jsonc"), &part("p0", &[]));
        let at = root.join(linked);
        let target = match linked {
            "parts/p0/part.jsonc" | "scene.jsonc" => away.join("secret.txt"),
            "parts/p0" => away.join("parts/p0"),
            _ => away.join("parts"),
        };
        if at.is_dir() {
            fs::remove_dir_all(&at).unwrap();
        } else {
            fs::remove_file(&at).unwrap();
        }
        symlink(&target, &at).unwrap();
        for args in [&["check"][..], &["lint"], &["nets"], &["check", "--json"]] {
            let (code, stdout, stderr) = run_within(&root, args, Duration::from_secs(60));
            assert_eq!(code, Some(1), "{linked} {args:?}: {stdout}{stderr}");
            assert!(
                !stdout.contains("SECRET") && !stderr.contains("SECRET"),
                "{linked} {args:?}: {stdout}{stderr}"
            );
            assert!(
                stdout.contains("outside the project's folder"),
                "{linked} {args:?}: {stdout}{stderr}"
            );
        }
    }
}

/// A registry source whose `parts/` or `registry.jsonc` is a link is refused, as a link inside
/// a part's folder is, so `orbe registry build` reads nothing outside the source.
#[test]
fn registry_build_reads_nothing_through_a_linked_parts_folder_or_manifest() {
    for linked in ["parts", "registry.jsonc"] {
        let outer = tempfile::tempdir().unwrap();
        let away = outer.path().join("away");
        write(
            &away.join("registry.jsonc"),
            "{ \"format\": 1, \"name\": \"@x\" }\n",
        );
        write(&away.join("parts/p0/part.jsonc"), &part("p0", &[]));
        let src = outer.path().join("src");
        write(
            &src.join("registry.jsonc"),
            "{ \"format\": 1, \"name\": \"@x\" }\n",
        );
        write(&src.join("parts/p0/part.jsonc"), &part("p0", &[]));
        let at = src.join(linked);
        if at.is_dir() {
            fs::remove_dir_all(&at).unwrap();
        } else {
            fs::remove_file(&at).unwrap();
        }
        symlink(away.join(linked), &at).unwrap();
        let (code, stdout, stderr) = run_within(
            outer.path(),
            &["registry", "build", "src", "out"],
            Duration::from_secs(60),
        );
        assert_eq!(code, Some(1), "{linked}: {stdout}{stderr}");
        assert!(stderr.contains("is a link"), "{linked}: {stderr}");
        assert!(!outer.path().join("out").exists(), "{linked}");
    }
}

/// A usage error quotes the argument it could not read, and clap printed it as it was, so an
/// argument such as one a script built from a file name could recolour the terminal or reorder
/// the line. That message prints through the same place as every other now.
#[test]
fn a_usage_error_prints_no_control_or_format_character_an_argument_held() {
    let project = tempfile::tempdir().unwrap();
    let hostile = "\u{1b}[31m\r\u{9b}31m\u{202e}\u{2066}\u{2028}\u{2029}\u{e0001}EVIL";
    for args in [
        vec!["check".to_string(), format!("--{hostile}")],
        vec![hostile.to_string()],
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, stdout, stderr) = run_within(project.path(), &args, Duration::from_secs(60));
        assert_eq!(code, Some(2), "{args:?}: {stdout}{stderr}");
        assert!(stderr.contains("EVIL"), "{args:?}: {stderr}");
        for c in hostile
            .chars()
            .filter(|c| !c.is_ascii_alphanumeric() && *c != '[')
        {
            assert!(
                !stdout.contains(c) && !stderr.contains(c),
                "{args:?} printed {c:?}: {stdout}{stderr}"
            );
        }
    }
}

/// A word the JSON reader could not read that starts with a digit gets a hint that quotes it.
/// The hint quoted all of it, so a scene of one word of megabytes printed megabytes. It quotes
/// the word's start now.
#[test]
fn a_hint_quotes_only_the_start_of_a_long_word() {
    let project = tempfile::tempdir().unwrap();
    let word = format!("1{}", "a".repeat(1 << 20));
    write(
        &project.path().join("scene.jsonc"),
        &format!("{{ \"format\": 4, \"parts\": {{ \"x\": {word} }} }}\n"),
    );
    let (code, stdout, stderr) = run_within(project.path(), &["check"], Duration::from_secs(60));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stdout.contains(&format!("not 1{}...", "a".repeat(39))),
        "{}",
        &stdout[..stdout.len().min(2000)]
    );
    assert!(stdout.len() < 2000, "{} bytes", stdout.len());
}

/// A folder beside `project` holding a file with a secret, another project whose test prints
/// it, and `project` with a scene and a test folder.
fn with_outside(outer: &Path, secret: &str) -> std::path::PathBuf {
    write(&outer.join("away/secret.txt"), &format!("{secret}\n"));
    write(&outer.join("away/other/scene.jsonc"), "{}\n");
    write(
        &outer.join("away/other/tests/secret.test"),
        &format!("bogus_{secret}\n"),
    );
    let root = outer.join("project");
    write(&root.join("scene.jsonc"), &scene(&[]));
    fs::create_dir_all(root.join("tests")).unwrap();
    root
}

/// `orbe test` opened the scene a test's `open` named wherever it was, through an absolute
/// path, a `..` or a folder that was a link out of the project, and a finding quoted the file.
/// It read a `tests/` that was a link to another project's, and a test file that was a link
/// out, and printed what they held. A test now opens only a scene in its project's folder, by
/// name, and reads its tests only inside the project.
#[test]
fn orbe_test_reads_nothing_outside_the_project() {
    let secret = "123SECRET_LEAK_TOKEN";
    let outer = tempfile::tempdir().unwrap();
    let outer = outer.path().canonicalize().unwrap();
    let root = with_outside(&outer, secret);
    let away = outer.join("away/secret.txt");
    symlink(outer.join("away"), root.join("sub")).unwrap();
    symlink(&away, root.join("link.jsonc")).unwrap();
    for open in [
        away.display().to_string(),
        "../away/secret.txt".into(),
        "sub/secret.txt".into(),
        "link.jsonc".into(),
    ] {
        write(&root.join("tests/a.test"), &format!("open {open}\n"));
        let (code, stdout, stderr) = run_within(&root, &["test"], Duration::from_secs(60));
        assert_eq!(code, Some(2), "{open}: {stdout}{stderr}");
        assert!(
            !stdout.contains("SECRET") && !stderr.contains("SECRET"),
            "{open}: {stdout}{stderr}"
        );
        assert!(
            stdout.contains("is not a scene in the project's folder"),
            "{open}: {stdout}{stderr}"
        );
    }

    let other = outer.join("away/other/tests");
    for linked in ["tests", "tests/a.test", "tests/b.test"] {
        let root = with_outside(&outer.join(linked.replace('/', "-")), secret);
        let at = root.join(linked);
        let target = match linked {
            "tests" => other.clone(),
            "tests/a.test" => other.join("secret.test"),
            _ => away.clone(),
        };
        let _ = fs::remove_dir_all(&at);
        symlink(&target, &at).unwrap();
        // A folder named on the command line is read as named, so `tests` itself is not.
        let named = if linked == "tests" { "." } else { linked };
        for args in [&["test"][..], &["test", "--json"], &["test", named]] {
            let (code, stdout, stderr) = run_within(&root, args, Duration::from_secs(60));
            assert!(
                code.is_some_and(|code| code != 0),
                "{linked} {args:?}: {stdout}{stderr}"
            );
            assert!(
                !stdout.contains("SECRET") && !stderr.contains("SECRET"),
                "{linked} {args:?}: {stdout}{stderr}"
            );
            assert!(
                !stdout.contains("away") && !stderr.contains("away"),
                "{linked} {args:?}: {stdout}{stderr}"
            );
        }
    }
}

/// Makes `path` a file of `bytes` bytes that takes no room on the disk.
fn sparse(path: &Path, bytes: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create(path).unwrap().set_len(bytes).unwrap();
}

/// Each file was read up to 256 MiB, but `orbe check` and `orbe registry build` held every file
/// they read, so a few large files that take no room on the disk filled the memory, and the
/// run aborted when an allocation failed. One command now reads at most 256 MiB in all, and
/// says so.
#[test]
fn one_command_reads_at_most_its_budget_across_every_file() {
    let big = 130 * 1024 * 1024;
    let capped = |dir: &Path, args: &[&str]| {
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                "ulimit -v 655360 2>/dev/null; exec \"$0\" \"$@\"",
                env!("CARGO_BIN_EXE_orbe"),
            ])
            .args(args);
        run_command(command, dir, Duration::from_secs(60))
    };
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let ids: Vec<String> = (0..6).map(|i| format!("p{i}")).collect();
    for id in &ids {
        sparse(&root.join(format!("parts/{id}/part.jsonc")), big);
    }
    write(&root.join("scene.jsonc"), &scene(&ids));
    let (code, stdout, stderr) = capped(root, &["check"]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        stdout.contains("past 256 MiB, the most orbe reads in one command\n  hint: the files of a real project come to a few MB; remove what is larger"),
        "{stdout}{stderr}"
    );

    let src = root.join("src");
    write(
        &src.join("registry.jsonc"),
        "{ \"format\": 1, \"name\": \"@x\" }\n",
    );
    write(&src.join("parts/p0/part.jsonc"), &part("p0", &[]));
    for i in 0..6 {
        sparse(&src.join(format!("parts/p0/b{i}.bin")), big);
    }
    let (code, stdout, stderr) = capped(root, &["registry", "build", "src", "out"]);
    assert_eq!(code, Some(3), "{stdout}{stderr}");
    assert!(
        stderr.contains("past 256 MiB, the most orbe reads in one command"),
        "{stdout}{stderr}"
    );
}

/// `orbe check` looked for a part's folder and listed it through a `parts/` or a part folder
/// that was a link out of the project, before the read that refused it, and a `./` path to a
/// part through such a link. What it said told whether a name out there was a folder, a file
/// or nothing, and whether it could be read. Every part reached through a link out is now
/// refused the same way, and nothing out there is looked at.
#[test]
fn orbe_check_tells_nothing_of_what_is_outside_the_project() {
    use std::os::unix::fs::PermissionsExt;
    let outer = tempfile::tempdir().unwrap();
    let away = outer.path().join("away");
    write(&away.join("exists-dir/note.txt"), "x\n");
    write(&away.join("exists-file"), "x\n");
    write(&away.join("exists.jsonc"), "x\n");
    let locked = outer.path().join("locked");
    fs::create_dir(&locked).unwrap();
    let names = ["exists-dir", "exists-file", "absent-name"];
    let check = |root: &Path| {
        let (code, stdout, stderr) = run_within(root, &["check"], Duration::from_secs(60));
        assert_eq!(code, Some(1), "{stdout}{stderr}");
        stdout
    };

    let root = outer.path().join("parts-out");
    write(&root.join("scene.jsonc"), &scene(&names.map(String::from)));
    symlink(&away, root.join("parts")).unwrap();
    let stdout = check(&root);
    for name in names {
        assert!(
            stdout.contains(&format!(
                "`parts/{name}/part.jsonc` is outside the project's folder"
            )),
            "{name}: {stdout}"
        );
    }
    assert!(!stdout.contains("part_missing"), "{stdout}");

    for linked in ["parts", "parts/p0"] {
        let root = outer.path().join(linked.replace('/', "-"));
        write(&root.join("scene.jsonc"), &scene(&["p0".into()]));
        fs::create_dir_all(root.join("parts")).unwrap();
        let _ = fs::remove_dir(root.join(linked));
        symlink(&locked, root.join(linked)).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let stdout = check(&root);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!stdout.contains("Permission denied"), "{linked}: {stdout}");
        assert!(
            stdout.contains("`parts/p0/part.jsonc` is outside the project's folder"),
            "{linked}: {stdout}"
        );
    }

    let root = outer.path().join("path-out");
    write(
        &root.join("scene.jsonc"),
        &scene(&["./sub/exists.jsonc".into(), "./sub/absent.jsonc".into()]),
    );
    symlink(&away, root.join("sub")).unwrap();
    let stdout = check(&root);
    for name in ["exists", "absent"] {
        assert!(
            stdout.contains(&format!(
                "`./sub/{name}.jsonc` is outside the project's folder"
            )),
            "{name}: {stdout}"
        );
    }
}
