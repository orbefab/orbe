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
#[expect(
    clippy::disallowed_methods,
    reason = "the clock bounds a run that hung"
)]
fn run_within(dir: &Path, args: &[&str], limit: Duration) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    registry_env::apply(&mut command);
    let mut child = command
        .args(args)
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
