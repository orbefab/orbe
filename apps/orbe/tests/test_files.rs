//! How `orbe test` finds a test's project, refuses what it cannot run, and exits, and how a
//! refusal reads: a failed `open`, a step past the stop, a ref with nothing to read.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{failed, orbe, project, ps, replies};

#[test]
fn a_test_file_outside_its_projects_tests_folder_is_refused() {
    let dir = project("open\n");
    fs::write(dir.path().join("smoke.test"), "open\nexpect @led1 off\n").unwrap();
    let run = orbe(dir.path(), &["test", "smoke.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "error[usage]: smoke.test is not in its project's tests/ folder\n  hint: its path is {}; its project is ., the nearest folder above it with orbe.jsonc, or else scene.jsonc; put the file in tests/\n",
            dir.path()
                .canonicalize()
                .unwrap()
                .join("smoke.test")
                .display()
        )
    );

    let alone = tempfile::tempdir().unwrap();
    fs::write(alone.path().join("smoke.test"), "open\n").unwrap();
    let run = orbe(alone.path(), &["test", "smoke.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .starts_with("error[usage]: smoke.test is in no orbe project\n"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_test_belongs_to_the_nearest_project_above_it() {
    let dir = project("open\n");
    let inner = dir.path().join("tests/proj");
    fs::create_dir_all(&inner).unwrap();
    fs::copy(dir.path().join("scene.jsonc"), inner.join("scene.jsonc")).unwrap();
    fs::write(inner.join("smoke.test"), "open\nexpect @led1 off\n").unwrap();
    let run = orbe(dir.path(), &["test", "tests/proj/smoke.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "error[usage]: tests/proj/smoke.test is not in its project's tests/ folder\n  hint: its path is {}; its project is tests/proj, the nearest folder above it with orbe.jsonc, or else scene.jsonc; put the file in tests/proj/tests/\n",
            inner.canonicalize().unwrap().join("smoke.test").display()
        )
    );
}

#[test]
fn a_test_run_inside_a_linked_tests_folder_opens_its_project() {
    let dir = project("open\nexpect @led1 off\n");
    fs::rename(dir.path().join("tests"), dir.path().join("checks")).unwrap();
    std::os::unix::fs::symlink("checks", dir.path().join("tests")).unwrap();
    let run = orbe(&dir.path().join("tests"), &["test", "-v", "a.test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("\n  opened ../scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
}

/// A `tests/` that is a link out of the project holds no test of it, whether the folder it
/// leads to belongs to another project or to none.
#[test]
fn a_tests_folder_that_leads_out_of_the_project_is_refused() {
    let dir = project("open\nexpect @led1 off\n");
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("scene.jsonc"), "{}\n").unwrap();
    let real = elsewhere.path().join("tests");
    fs::create_dir(&real).unwrap();
    fs::create_dir(real.join("sub")).unwrap();
    fs::copy(dir.path().join("tests/a.test"), real.join("a.test")).unwrap();
    fs::remove_dir_all(dir.path().join("tests")).unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join("tests")).unwrap();

    for named in ["tests/sub/../a.test", "tests/a.test"] {
        let run = orbe(dir.path(), &["test", named]);
        assert_eq!(run.code, 2, "{named}: {}{}", run.stdout, run.stderr);
        assert_eq!(
            run.stderr,
            format!(
                "error[usage]: {named} is reached through a link that leads out of the project's folder, and orbe runs only the project's own tests\n  hint: copy the tests into the project's tests/ folder\n"
            )
        );
    }
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        "error[usage]: tests is a link that leads out of the project's folder, and orbe runs only the project's own tests\n  hint: copy the tests into the project's tests/ folder\n"
    );
}

/// A test in a folder under `tests/`, or under a `tests/` that is a link to a folder in the
/// project, runs when named.
#[test]
fn a_test_below_tests_runs_by_name() {
    let dir = project("open\nexpect @led1 off\n");
    fs::create_dir(dir.path().join("tests/sub")).unwrap();
    fs::copy(
        dir.path().join("tests/a.test"),
        dir.path().join("tests/sub/b.test"),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "tests/sub/b.test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    fs::rename(dir.path().join("tests"), dir.path().join("checks")).unwrap();
    std::os::unix::fs::symlink("checks", dir.path().join("tests")).unwrap();
    for named in ["tests/sub/b.test", "tests/a.test", "."] {
        let run = orbe(dir.path(), &["test", named]);
        assert_eq!(run.code, 0, "{named}: {}{}", run.stdout, run.stderr);
    }
}

/// A copy of `project`, which passes, at `at`.
fn project_at(at: &std::path::Path) {
    let dir = project("open\nexpect @led1 off\n");
    live::common::copy_dir(dir.path(), at);
}

/// A test's project is the nearest folder on the named path that holds `orbe.jsonc`, else
/// the nearest that holds `scene.jsonc`, each followed as the system follows it, the way `orbe check` follows the folder
/// of the scene it is named. So a project behind a link of the user's own, such as a home
/// folder on another disk, a release a workspace links, a checkout opened through a link or a
/// folder of the system's that is a link, runs by any path to it, whatever else the folders
/// above it hold, and a `..` after a link leads where the system takes it.
#[test]
fn a_test_path_runs_through_links_above_its_project() {
    use std::os::unix::fs::symlink;
    let outer = tempfile::tempdir().unwrap();
    let outer = outer.path().canonicalize().unwrap();
    let home = outer.join("home");
    // A home folder that holds a `tests/` and a `parts/` of its own.
    fs::create_dir_all(home.join("tests")).unwrap();
    fs::create_dir_all(home.join("parts")).unwrap();
    // `~/work` is a link to another disk, which holds a project beside it.
    project_at(&outer.join("disk2/work/proj"));
    project_at(&outer.join("disk2/sib"));
    symlink(outer.join("disk2/work"), home.join("work")).unwrap();
    // A workspace's `current` is a link to a release beside the workspace, and `mine` a link
    // to a project in it.
    project_at(&outer.join("releases/v1/proj"));
    fs::create_dir_all(outer.join("workspace")).unwrap();
    symlink("../releases/v1", outer.join("workspace/current")).unwrap();
    symlink("../releases/v1/proj", outer.join("workspace/mine")).unwrap();
    // A checkout, which holds `parts/`, opened through a link.
    project_at(&outer.join("disk2/orbe/blocks/lamp"));
    fs::create_dir_all(outer.join("disk2/orbe/parts")).unwrap();
    symlink(outer.join("disk2/orbe"), home.join("orbe")).unwrap();
    // A folder below the root that is a link to a folder beside it, as `/var/run` is to `/run`.
    project_at(&outer.join("run/proj"));
    fs::create_dir_all(outer.join("var")).unwrap();
    symlink("../run", outer.join("var/run")).unwrap();

    // The folder a shell's `$PWD` names after `cd ~/work/proj`, through the link.
    let pwd = home.join("work/proj");
    let shown = |path: std::path::PathBuf| path.display().to_string();
    let cases = [
        (home.clone(), "work/proj".to_string()),
        (home.clone(), "work/proj/tests/a.test".to_string()),
        (home.clone(), "work/../sib".to_string()),
        (outer.clone(), shown(pwd.clone())),
        (pwd.clone(), shown(pwd.clone())),
        (pwd.clone(), shown(pwd.join("tests/a.test"))),
        (outer.join("workspace"), "current/proj".to_string()),
        (
            outer.join("workspace"),
            "current/proj/tests/a.test".to_string(),
        ),
        (outer.join("workspace"), "mine".to_string()),
        (home.clone(), "orbe/blocks/lamp".to_string()),
        (home.clone(), "orbe/blocks/lamp/tests/a.test".to_string()),
        (outer.clone(), "var/run/proj".to_string()),
        (
            outer.clone(),
            shown(outer.join("var/run/proj/tests/a.test")),
        ),
    ];
    for (cwd, named) in cases {
        let run = orbe(&cwd, &["test", &named]);
        assert_eq!(run.code, 0, "{named}: {}{}", run.stdout, run.stderr);
        if !named.ends_with(".test") {
            let scene = format!("{named}/scene.jsonc");
            let run = orbe(&cwd, &["check", &scene]);
            assert_eq!(run.code, 0, "{scene}: {}{}", run.stdout, run.stderr);
        }
    }
}

/// A named path that is a link to a project, or passes through one, runs that project, as
/// `orbe check` reads the scene in it, wherever the link is. Below the project found that
/// way, a link that leads out of it is refused.
#[test]
fn a_test_path_that_is_a_link_to_a_project_runs_it() {
    use std::os::unix::fs::symlink;
    let outer = tempfile::tempdir().unwrap();
    let outer = outer.path().canonicalize().unwrap();
    project_at(&outer.join("other"));
    // A project whose `tests/` holds a link to another project and one to its test.
    project_at(&outer.join("proj"));
    symlink(outer.join("other"), outer.join("proj/tests/other")).unwrap();
    symlink(
        outer.join("other/tests/a.test"),
        outer.join("proj/tests/other.test"),
    )
    .unwrap();
    // A link to that `tests/` from a folder in no project.
    fs::create_dir_all(outer.join("home")).unwrap();
    symlink("../proj/tests", outer.join("home/proj_tests")).unwrap();
    // Two projects in a project, and a folder in it that is none, with links between them.
    project_at(&outer.join("outer"));
    project_at(&outer.join("outer/inner"));
    project_at(&outer.join("outer/sibling"));
    fs::create_dir_all(outer.join("outer/inner/sub")).unwrap();
    symlink("../../sibling", outer.join("outer/inner/sub/to_sibling")).unwrap();
    symlink("inner/sub", outer.join("outer/shortcut")).unwrap();
    symlink(
        "../../sibling/tests/a.test",
        outer.join("outer/inner/tests/sibling.test"),
    )
    .unwrap();
    fs::create_dir_all(outer.join("outer/bare")).unwrap();
    symlink("../sibling", outer.join("outer/bare/to_sibling")).unwrap();
    symlink("../sibling/tests", outer.join("outer/bare/sibling_tests")).unwrap();

    for (cwd, named) in [
        ("home", "proj_tests/other"),
        ("proj", "tests/other"),
        ("proj", "tests/other/tests/a.test"),
        ("outer", "shortcut/to_sibling"),
        ("outer/bare", "to_sibling"),
    ] {
        let cwd = outer.join(cwd);
        let run = orbe(&cwd, &["test", named]);
        assert_eq!(run.code, 0, "{named}: {}{}", run.stdout, run.stderr);
        if !named.ends_with(".test") {
            let scene = format!("{named}/scene.jsonc");
            let run = orbe(&cwd, &["check", &scene]);
            assert_eq!(run.code, 0, "{scene}: {}{}", run.stdout, run.stderr);
        }
    }

    let run = orbe(&outer.join("proj"), &["test", "tests/other.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        "error[usage]: tests/other.test is reached through a link that leads out of the project's folder, and orbe runs only the project's own tests\n  hint: copy the tests into the project's tests/ folder\n"
    );
    let run = orbe(&outer.join("outer"), &["test", "inner"]);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stderr,
        "error[io_error]: inner/tests/sibling.test: it is a link that leads out of the project's folder, and orbe runs only the project's own tests\n"
    );
    // The link stays in the project `outer`, so the file is that project's, and not in its
    // `tests/`.
    let run = orbe(&outer.join("outer/bare"), &["test", "sibling_tests/a.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr.starts_with(
            "error[usage]: sibling_tests/a.test is not in its project's tests/ folder\n"
        ),
        "{}",
        run.stderr
    );
    // From a folder in no project, a link into a project's `tests/` finds no project.
    let run = orbe(&outer.join("home"), &["test", "proj_tests/a.test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .starts_with("error[usage]: proj_tests/a.test is in no orbe project\n"),
        "{}",
        run.stderr
    );
}

/// A path that ends in a separator or in `/.` names a folder, as the system reads it, and a
/// `..` after a file finds nothing, so a test file named that way is not there.
#[test]
fn a_test_file_named_as_a_folder_is_not_there() {
    let dir = project("open\nexpect @led1 off\n");
    for named in [
        "tests/a.test/",
        "tests/a.test//",
        "tests/a.test/.",
        "tests/a.test/../a.test",
    ] {
        let run = orbe(dir.path(), &["test", named]);
        assert_eq!(run.code, 3, "{named}: {}{}", run.stdout, run.stderr);
        assert_eq!(
            run.stderr,
            format!(
                "error[io_error]: no test file or folder at {named}\n  hint: name a .test file or a project folder\n"
            )
        );
    }
    for named in ["tests/a.test", "tests/../tests/a.test", "./", "../{}/"] {
        let named = named.replace("{}", &dir.path().file_name().unwrap().to_string_lossy());
        let run = orbe(dir.path(), &["test", &named]);
        assert_eq!(run.code, 0, "{named}: {}{}", run.stdout, run.stderr);
    }
}

#[test]
fn the_working_folder_is_the_real_one_whatever_pwd_says() {
    let dir = project("open\nexpect @led1 off\n");
    let other = project("open\nexpect @led1 off\n");
    fs::remove_file(other.path().join("build/button.ino.hex")).unwrap();
    fs::create_dir(dir.path().join("tests/foo")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("tests"), other.path().join("jump")).unwrap();
    let spoof = other.path().join("jump/foo/../../tests");
    assert_eq!(
        spoof.canonicalize().unwrap(),
        dir.path().join("tests").canonicalize().unwrap()
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(["test", "-v", "a.test"])
        .current_dir(dir.path().join("tests"))
        .env("PWD", &spoof)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    assert!(
        stdout.contains("\n  opened ../scene.jsonc at t=0: "),
        "{stdout}"
    );
}

#[test]
fn a_test_run_from_inside_tests_opens_the_project_scene() {
    let dir = project("open\nexpect @led1 off\n");
    let run = orbe(&dir.path().join("tests"), &["test", "-v", "a.test"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout.contains("\n  opened ../scene.jsonc at t=0: "),
        "{}",
        run.stdout
    );
}

#[test]
fn a_test_with_no_commands_is_refused() {
    let dir = project("");
    fs::write(
        dir.path().join("tests/b.test"),
        "# TODO: write this test\n\n",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert_eq!(
        run.stdout,
        "FAIL tests/a.test\n  error[usage]: tests/a.test has no commands\n    hint: write live commands with `expect` lines, such as `open` and `expect @led1 off`\n\
         FAIL tests/b.test\n  error[usage]: tests/b.test has no commands\n    hint: write live commands with `expect` lines, such as `open` and `expect @led1 off`\n\
         0 passed, 2 failed\n"
    );
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 2);
    assert_eq!(run.json()["data"]["tests"][0]["error"]["code"], "usage");
}

#[test]
fn an_unreadable_tests_folder_is_an_io_error() {
    let dir = project("open\n");
    let tests = dir.path().join("tests");
    let mode = |m| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tests, fs::Permissions::from_mode(m)).unwrap();
    };
    mode(0o000);
    let readable = fs::read_dir(&tests).is_ok();
    let run = orbe(dir.path(), &["test"]);
    mode(0o755);
    if readable {
        return;
    }
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(
        run.stderr
            .starts_with("error[io_error]: cannot read tests: Permission denied"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_test_exits_as_orbe_check_does() {
    let exit = |test: &str| orbe(project(test).path(), &["test"]).code;
    assert_eq!(exit("open\nexpect @led1 lit\n"), 1, "a failed expect");
    assert_eq!(
        exit("open\nstep --until @led1 lit --timeout 1ms\n"),
        1,
        "a failed until"
    );
    assert_eq!(exit("open\npress @r1\n"), 1, "a runtime refusal");
    assert_eq!(exit("open\nstpe 10ms\n"), 2, "a malformed line");
    assert_eq!(
        exit("open\nexpect serial contains \"\"\n"),
        2,
        "an empty match"
    );
    assert_eq!(exit("open nope.jsonc\n"), 3, "a missing scene");

    let dir = project("open\nexpect @led1 lit\n");
    fs::write(dir.path().join("tests/b.test"), "open nope.jsonc\n").unwrap();
    assert_eq!(
        orbe(dir.path(), &["test"]).code,
        3,
        "the worst file decides"
    );
}

#[test]
fn a_failed_open_leaves_the_running_session() {
    let json = replies("open\nstep 20ms\nopen missing.jsonc\n");
    let reopen = &json[2];
    assert_eq!(reopen["error"]["code"], "io_error");
    assert_eq!(
        (Some(ps(&reopen["t_ms"])), reopen["state"].as_str()),
        (Some(20_000_000_000), Some("paused")),
        "{reopen}"
    );

    let dir = project("open\nstep 20ms\nopen missing.jsonc\n");
    fs::write(
        dir.path().join("tests/b.test"),
        "open\nstep 20ms\nopen bad.jsonc\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("bad.jsonc"),
        "{ \"format\": 1, \"parts\": {} ",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    let reply = &run.json()["data"]["tests"][1]["replies"][2]["reply"];
    assert_eq!(ps(&reply["t_ms"]), 20_000_000_000u64, "{reply}");
}

#[test]
fn a_json_open_refusal_carries_its_findings() {
    let dir = project("open\n");
    fs::remove_dir_all(dir.path().join("parts/led-5mm")).unwrap();
    fs::remove_dir_all(dir.path().join("parts/resistor-axial")).unwrap();
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1);
    let entry = &run.json()["data"]["tests"][0];
    assert_eq!(entry["error"]["code"], "part_missing");
    assert!(
        !entry["error"]["hint"].as_str().unwrap().contains("above"),
        "{entry}"
    );
    let found = entry["data"]["diagnostics"].as_array().unwrap();
    assert_eq!(found.len(), 2, "{entry}");
    for d in found {
        assert!(
            d["hint"].as_str().unwrap().starts_with("run `orbe add"),
            "{d}"
        );
    }
}

#[test]
fn a_step_past_the_stop_is_refused_before_it_runs() {
    let (error, entry) = failed("open\nstep 7201s\n");
    assert_eq!(error["code"], "past_stop", "{entry}");
    assert_eq!(
        error["message"],
        "the step would end past the session's 2-hour stop"
    );
    assert_eq!(
        error["hint"],
        "the session has 7200s left; step at most that"
    );

    let held = replies("open\nstep 1s\nstep --until @led1 off --timeout 7200s\n");
    assert_eq!(
        held[2]["ok"], true,
        "an until that holds takes no time: {}",
        held[2]
    );
    assert_eq!(ps(&held[2]["t_ms"]), 1_000_000_000_000u64);

    let (error, _) = failed("open\nstep 18446744s\n");
    assert_eq!(error["code"], "past_stop");
    let (error, _) = failed("open\nstep 18446744073709552s\n");
    assert_eq!(error["code"], "usage");
}

#[test]
fn a_ref_with_nothing_to_read_says_what_can_be_read() {
    let (error, _) = failed("open\nget @nano.mcu\n");
    assert_eq!(error["code"], "no_reading", "{error}");
    assert_eq!(error["message"], "`nano.mcu` has no reading of its own");
    let hint = error["hint"].as_str().unwrap();
    assert!(hint.starts_with("read one of its pins: "), "{hint}");
    assert!(hint.contains("PB5"), "{hint}");

    let (error, _) = failed("open\nget @nano\n");
    assert_eq!(error["code"], "no_reading", "{error}");
    let hint = error["hint"].as_str().unwrap();
    assert!(hint.contains("D13"), "{hint}");
    assert!(hint.contains("parts: "), "{hint}");

    let (error, _) = failed("open\nget @led1.ib\n");
    assert_eq!(error["code"], "no_reading", "{error}");
    assert_eq!(
        error["hint"],
        "`led1` reports i, v and p; readings: brightness"
    );

    let (error, _) = failed("open\nget @nano.D9.i\n");
    assert_eq!(error["code"], "unknown_ref", "{error}");
    assert_eq!(
        error["message"],
        "@nano.D9.i: `nano.D9` is a pin, read as `@nano.D9`, and a quantity such as current is read on a part"
    );
    let hint = error["hint"].as_str().unwrap();
    assert!(
        hint.starts_with("`btn1` reports i, v and p; `r2` reports i, v and p; `r1` reports i, v and p; `led1` reports i, v and p; `nano."),
        "{hint}"
    );
    assert!(hint.contains("and ") && hint.contains(" more"), "{hint}");
    assert_eq!(hint.matches('`').count(), 10, "{hint}");

    let (error, _) = failed("open\nget @nano.mcu.i\n");
    let hint = error["hint"].as_str().unwrap();
    assert!(
        hint.starts_with("`nano.mcu` reports no quantity; read one of its pins: "),
        "{hint}"
    );
    assert!(hint.contains("PB5"), "{hint}");

    let (error, _) = failed("open two-buttons.jsonc\nget @btn1.i\n");
    assert_eq!(error["code"], "no_reading", "{error}");
    assert_eq!(error["hint"], "name one of its parts: r, sw");
}

#[test]
fn a_folder_named_like_a_test_file_is_skipped_and_the_run_summarizes() {
    let dir = project("open\nexpect @led1 off\n");
    fs::create_dir(dir.path().join("tests/mid.test")).unwrap();
    fs::write(dir.path().join("tests/z.test"), "open\nexpect @led1 off\n").unwrap();
    let run = orbe(dir.path(), &["test", "--jobs", "1"]);
    assert_eq!(
        (
            run.code,
            unhashed(&run.stdout).as_str(),
            run.stderr.as_str()
        ),
        (
            0,
            "PASS tests/a.test (scene.jsonc)\nPASS tests/z.test (scene.jsonc)\n2 passed, 0 failed\n\
             Build scene.jsonc: not fully checked, 0s simulated in 2 tests\n  not checked  nano never started its sketch in any of 2 runs, the longest 0s simulated\n  exercise     no test drove btn1.\n  orbe ...\n",
            ""
        )
    );

    fs::remove_file(dir.path().join("tests/a.test")).unwrap();
    fs::remove_file(dir.path().join("tests/z.test")).unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr.starts_with("error[usage]: no tests in tests\n"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("Is a directory"), "{}", run.stderr);
}

#[test]
fn a_utf8_byte_order_mark_on_a_scene_or_a_test_is_accepted() {
    let dir = project("open\nexpect @led1 off\n");
    for name in ["scene.jsonc", "tests/a.test"] {
        let path = dir.path().join(name);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("\u{feff}{text}")).unwrap();
    }
    let check = orbe(dir.path(), &["check", "scene.jsonc"]);
    assert_eq!(check.code, 0, "{}{}", check.stdout, check.stderr);
    assert!(
        check.stdout.starts_with("scene.jsonc: ok"),
        "{}",
        check.stdout
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(
        (
            run.code,
            unhashed(&run.stdout).as_str(),
            run.stderr.as_str()
        ),
        (
            0,
            "PASS tests/a.test (scene.jsonc)\n1 passed, 0 failed\n\
             Build scene.jsonc: not fully checked, 0s simulated\n  not checked  nano never started its sketch in the 0s simulated\n  exercise     no test drove btn1.\n  orbe ...\n",
            ""
        )
    );
}

#[test]
fn a_test_with_no_expect_line_fails() {
    let dir = project("open\n");
    fs::write(
        dir.path().join("tests/b.test"),
        "open\nstep 10ms\nget @led1\n",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert_eq!(
        unhashed(&run.stdout),
        "FAIL tests/a.test (scene.jsonc)\n  error[usage]: tests/a.test has no `expect` line, so it checks nothing\n    hint: add an `expect` line, such as `expect @led1 off` or `expect no diagnostics`\n\
         FAIL tests/b.test (scene.jsonc)\n  error[usage]: tests/b.test has no `expect` line, so it checks nothing\n    hint: add an `expect` line, such as `expect @led1 off` or `expect no diagnostics`\n\
         0 passed, 2 failed\n\
         Build scene.jsonc: 2 failed tests, not fully checked, led1 never checked, 10ms simulated in 2 tests\n  not checked  nano never started its sketch in any of 2 runs, the longest 10ms simulated\n  exercise     no test drove btn1, and no `expect` read led1.\n  orbe ...\n"
    );
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    let json = run.json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["data"]["tests"][0]["ok"], false);
    assert_eq!(json["data"]["tests"][0]["scene"], "scene.jsonc");
    assert_eq!(json["data"]["tests"][0]["error"]["code"], "usage");
    assert!(
        json["data"]["tests"][0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("checks nothing"),
        "{}",
        json
    );
}

#[test]
fn orbe_test_names_the_scene_each_test_opened() {
    let dir = project("open\nexpect @led1 off\n");
    fs::copy(dir.path().join("scene.jsonc"), dir.path().join("alt.jsonc")).unwrap();
    fs::write(
        dir.path().join("tests/b.test"),
        "open alt.jsonc\nexpect @led1 off\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("tests/c.test"),
        "open alt.jsonc\nexpect @led1 lit\n",
    )
    .unwrap();

    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    assert!(
        run.stdout.contains("PASS tests/a.test (scene.jsonc)\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("PASS tests/b.test (alt.jsonc)\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("FAIL tests/c.test:2 (alt.jsonc): expect @led1 lit\n"),
        "{}",
        run.stdout
    );

    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1, "{}", run.stdout);
    let tests = run.json()["data"]["tests"].as_array().unwrap().clone();
    assert_eq!(tests[0]["file"], "tests/a.test");
    assert_eq!(tests[0]["scene"], "scene.jsonc");
    assert_eq!(tests[0]["ok"], true);
    assert_eq!(tests[1]["file"], "tests/b.test");
    assert_eq!(tests[1]["scene"], "alt.jsonc");
    assert_eq!(tests[1]["ok"], true);
    assert_eq!(tests[2]["file"], "tests/c.test");
    assert_eq!(tests[2]["scene"], "alt.jsonc");
    assert_eq!(tests[2]["ok"], false);
}

/// Copies `blocks/nano-oled` into a temporary project with its `tests/` replaced by `tests`. A
/// 1 Gohm pull-down on `A5` keeps its I2C bus off records, so the run solves each edge and runs
/// much slower than real time during its I2C transfer after t=188ms, 122 ms after its sketch
/// starts.
fn slow_oled_project(tests: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    live::common::copy_dir(&live::common::repo().join("blocks/nano-oled"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    let scene = dir.path().join("scene.jsonc");
    let mut text = fs::read_to_string(&scene).unwrap();
    for (after, line) in [
        (
            "\"oled\": { \"type\": \"oled-ssd1306-128x64\" },\n",
            "    \"r_keep\": { \"type\": \"resistor-axial\", \"resistance\": \"1G\" },\n",
        ),
        (
            "// VCC in a21, SCL in a22, SDA in a23\n",
            "    \"r_keep\": { \"on\": { \"a\": \"bb.a9\" }, \"rotate\": [0, 0, -90] },\n",
        ),
        (
            "// A4 to SDA\n",
            "    [\"bb.a14\", \"bb.W10\"], // GND to the rail under r_keep\n",
        ),
    ] {
        let at = text.find(after).expect(after) + after.len();
        text.insert_str(at, line);
    }
    fs::write(&scene, text).unwrap();
    live::common::link_parts(dir.path());
    fs::remove_dir_all(dir.path().join("tests")).unwrap();
    fs::create_dir(dir.path().join("tests")).unwrap();
    for (name, body) in tests {
        fs::write(dir.path().join("tests").join(name), body).unwrap();
    }
    dir
}

fn orbe_with_env(dir: &std::path::Path, args: &[&str], envs: &[(&str, &str)]) -> live::Run {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_orbe"));
    registry_env::apply(&mut command);
    command
        .args(args)
        .current_dir(dir)
        .env_remove("ORBE_TEST_STEP_BUDGET")
        .env_remove("ORBE_TEST_STEP_PROGRESS")
        .env_remove("ORBE_TEST_HANG_AT")
        .env_remove("ORBE_TEST_SLICE_WALL")
        .env_remove("ORBE_TEST_STALL")
        .env_remove("ORBE_TEST_HANG_SLEEPS")
        .env_remove("ORBE_TEST_CPU_SHARE")
        .env_remove("ORBE_TEST_CPU_SHARE_FOR");
    for (key, value) in envs {
        command.env(key, value);
    }
    let output = command.output().unwrap();
    live::Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

#[test]
fn a_slow_test_step_hits_step_timeout_and_the_remaining_tests_still_run() {
    let dir = slow_oled_project(&[
        (
            "a_slow.test",
            "open\nstep 188ms\nstep 3000ms\nexpect no diagnostics\n",
        ),
        ("b_after.test", "open\nstep 10ms\nexpect no diagnostics\n"),
    ]);

    // Default limit path (shortened via the debug-only seam so the test runs quickly).
    let run = orbe_with_env(dir.path(), &["test"], &[("ORBE_TEST_STEP_BUDGET", "200ms")]);
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("TIMEOUT tests/a_slow.test:3 (scene.jsonc): step 3000ms\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("error[step_timeout]: step stopped at t="),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("of the 3s asked"), "{}", run.stdout);
    assert!(
        run.stdout.contains("after the 200ms wall-time limit"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("slower than real time"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("--step-timeout"), "{}", run.stdout);
    assert!(
        run.stdout
            .contains("PASS tests/b_after.test (scene.jsonc)\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("1 passed, 0 failed, 1 timed out\n"),
        "{}",
        run.stdout
    );
    if together() {
        assert!(
            run.stderr.contains(
                "tests/a_slow.test ran out of time while others ran. Ran it again alone: timed out.\n"
            ) && run.stderr.contains("Ran 2 test files at a time. "),
            "{}",
            run.stderr
        );
    }
    // The verdict counts it as timed out, not failed, and does not read clean.
    assert!(
        run.stdout
            .contains("Build scene.jsonc: 1 timed out test, oled never checked, "),
        "{}",
        run.stdout
    );

    // Same timeout with explicit `--step-timeout` and `--json`.
    let json_run = orbe(dir.path(), &["test", "--step-timeout", "200ms", "--json"]);
    assert_eq!(json_run.code, 1, "{}{}", json_run.stdout, json_run.stderr);
    assert!(json_run.stderr.is_empty(), "{}", json_run.stderr);
    let envelope = json_run.json();
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["data"]["passed"], 1, "{envelope}");
    assert_eq!(envelope["data"]["failed"], 0, "{envelope}");
    assert_eq!(envelope["data"]["timed_out"], 1, "{envelope}");
    let tests = envelope["data"]["tests"].as_array().unwrap();
    assert_eq!(tests[0]["file"], "tests/a_slow.test");
    assert_eq!(tests[0]["ok"], false);
    assert_eq!(tests[0]["timed_out"], true);
    assert!(tests[1].get("timed_out").is_none(), "{envelope}");
    assert_eq!(tests[0]["line"], 3);
    assert_eq!(tests[0]["error"]["code"], "step_timeout");
    let msg = tests[0]["error"]["message"].as_str().unwrap();
    assert!(msg.contains("slower than real time"), "{msg}");
    assert!(msg.contains("of the 3s asked"), "{msg}");
    assert_eq!(tests[1]["file"], "tests/b_after.test");
    assert_eq!(tests[1]["ok"], true);
    let verdict = &envelope["data"]["verdicts"][0];
    assert_eq!(verdict["clean"], false, "{verdict}");
    assert_eq!(verdict["failed"], 0, "{verdict}");
    assert_eq!(verdict["timed_out"], 1, "{verdict}");
    let line = verdict["lines"][0].as_str().unwrap();
    assert!(
        line.starts_with("Build scene.jsonc: 1 timed out test, oled never checked, "),
        "{verdict}"
    );
}

#[test]
fn step_timeout_flag_raises_limit_and_handles_until_and_usage() {
    let dir = slow_oled_project(&[(
        "a.test",
        "open\nstep 188ms\nstep 2ms\nexpect no diagnostics\n",
    )]);

    // Too short: fails with step_timeout.
    let short = orbe(dir.path(), &["test", "--step-timeout", "1ms"]);
    assert_eq!(short.code, 1, "{}{}", short.stdout, short.stderr);
    assert!(
        short.stdout.contains("error[step_timeout]:"),
        "{}",
        short.stdout
    );

    // Longer limit: passes (both after and before the subcommand).
    let long = orbe(dir.path(), &["test", "--step-timeout", "30s"]);
    assert_eq!(long.code, 0, "{}{}", long.stdout, long.stderr);
    let before = orbe(dir.path(), &["--step-timeout", "30s", "test"]);
    assert_eq!(before.code, 0, "{}{}", before.stdout, before.stderr);

    // `step --until` hitting the wall-time limit fails with `step_timeout`.
    let until_dir = slow_oled_project(&[(
        "until.test",
        "open\nstep 1ms\nstep --until @nano.D13 high --timeout 600s\nexpect no diagnostics\n",
    )]);
    let until = orbe(until_dir.path(), &["test", "--step-timeout", "200ms"]);
    assert_eq!(until.code, 1, "{}{}", until.stdout, until.stderr);
    assert!(
        until
            .stdout
            .contains("error[step_timeout]: step --until stopped at t="),
        "{}",
        until.stdout
    );
    assert!(
        until.stdout.contains("of the 600s timeout"),
        "{}",
        until.stdout
    );
    assert!(
        until.stdout.contains("expected: @nano.D13 high"),
        "{}",
        until.stdout
    );
    assert!(until.stdout.contains("--step-timeout"), "{}", until.stdout);

    // Help documents `--step-timeout` and the 120s default.
    let help = orbe(dir.path(), &["test", "--help"]);
    assert_eq!(help.code, 0, "{}{}", help.stdout, help.stderr);
    assert!(help.stdout.contains("--step-timeout"), "{}", help.stdout);
    assert!(help.stdout.contains("120s"), "{}", help.stdout);

    // Invalid `--step-timeout` is a usage error (exit 2) in text and JSON.
    for bad in ["0s", "nope"] {
        let text = orbe(dir.path(), &["test", "--step-timeout", bad]);
        assert_eq!(text.code, 2, "{bad}: {}{}", text.stdout, text.stderr);
        assert!(
            text.stderr.contains("error[usage]:"),
            "{bad}: {}",
            text.stderr
        );

        let json = orbe(dir.path(), &["test", "--step-timeout", bad, "--json"]);
        assert_eq!(json.code, 2, "{bad}: {}{}", json.stdout, json.stderr);
        assert!(json.stderr.is_empty(), "{bad}: {}", json.stderr);
        assert_eq!(json.json()["error"]["code"], "usage");
    }
}

/// A long step prints its progress again and again, so the time it shows moves. `--json`
/// prints none.
#[test]
fn a_long_test_prints_progress_lines_whose_time_moves_unless_json() {
    let dir = slow_oled_project(&[(
        "a.test",
        "open\nstep 188ms\nstep 2ms\nstep 2ms\nexpect no diagnostics\n",
    )]);

    let run = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "30s"],
        &[("ORBE_TEST_STEP_PROGRESS", "1ms")],
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let reached: Vec<u64> = run
        .stderr
        .lines()
        .filter(|line| line.starts_with("tests/a.test:2: "))
        .map(|line| {
            let after_t = line
                .split_once(": still running at ")
                .and_then(|(_, rest)| rest.split_once(" after "))
                .filter(|(_, wall)| wall.ends_with(" s"))
                .map(|(reached, _)| reached)
                .unwrap_or_else(|| panic!("unexpected progress line: {line}"));
            orbe_session::Duration::parse(after_t)
                .unwrap_or_else(|_| panic!("{line}"))
                .as_ps()
        })
        .collect();
    assert!(reached.len() >= 2, "{}", run.stderr);
    assert!(reached.windows(2).all(|w| w[0] < w[1]), "{}", run.stderr);

    let json = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "30s", "--json"],
        &[("ORBE_TEST_STEP_PROGRESS", "1ms")],
    );
    assert_eq!(json.code, 0, "{}{}", json.stdout, json.stderr);
    assert!(json.stderr.is_empty(), "{}", json.stderr);
    assert_eq!(json.json()["ok"], true);
}

/// Whether this machine has the threads for two files at once.
fn together() -> bool {
    std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4)
}

/// Files that run together print and keep what they do one by one, whichever ends first: with a
/// failing file, with one that cannot be read, and with a step that hangs, which ends the run
/// after the reports of the files before it.
#[test]
fn files_that_run_together_give_what_one_by_one_gives() {
    let dir = project("open\nstep 2s\nexpect no diagnostics\n");
    fs::write(
        dir.path().join("orbe.jsonc"),
        r#"{ "format": 1, "parts": {} }"#,
    )
    .unwrap();
    // The part files are links to ones every test shares, and the record tells of a file whose
    // change time moves during a run, as each new link to it does.
    let (parts, linked) = (dir.path().join("parts"), dir.path().join(".linked"));
    fs::rename(&parts, &linked).unwrap();
    live::common::copy_dir(&linked, &parts);
    let test = |name: &str, body: &str| fs::write(dir.path().join("tests").join(name), body);
    test("b.test", "open\nstep 1ms\nexpect @led1 lit\n").unwrap();
    test("c.test", "open\nstep 1ms\nexpect no diagnostics\n").unwrap();
    let kept = dir.path().join(".orbe/verdict/scene.jsonc.json");
    let run = |args: &[&str], envs: &[(&str, &str)]| {
        let _ = fs::remove_dir_all(dir.path().join(".orbe"));
        let run = orbe_with_env(dir.path(), &[&["test"], args].concat(), envs);
        (run.code, run.stdout, fs::read(&kept).ok(), run.stderr)
    };
    for flags in [&["-v"][..], &["--json"]] {
        // First, since the record tells whether a file is older than its run, and a file system's
        // clock can be too coarse to say so of files just made.
        let two = run(&[flags, &["--jobs", "2"]].concat(), &[]).3;
        let alone = run(&[flags, &["--jobs", "1"]].concat(), &[]);
        let both = run(flags, &[]);
        assert_eq!(both.0, 1, "{}{}", both.1, both.3);
        assert!(both.2.is_some(), "{}", both.1);
        assert_eq!((&both.0, &both.1, &both.2), (&alone.0, &alone.1, &alone.2));
        let said = two.contains("Ran 2 test files at a time. Results are the same");
        assert_eq!(said, together() && flags == ["-v"], "{two}");
        assert!(!alone.3.contains("at a time"), "{}", alone.3);
    }

    test("d.test", "open\nstep 100ms\nexpect no diagnostics\n").unwrap();
    fs::write(dir.path().join("tests/a.test"), "open\nstep 2ms\n").unwrap();
    for jobs in ["1", "4"] {
        let args = ["--jobs", jobs, "--step-timeout", "500ms"];
        let (code, stdout, kept, stderr) = run(&args, &[("ORBE_TEST_HANG_AT", "5ms")]);
        assert_eq!(code, 1, "{stdout}{stderr}");
        let at = |text: &str| stdout.find(text).unwrap_or_else(|| panic!("{stdout}"));
        let ended = at("TIMEOUT tests/d.test:2: step 100ms\n  error[step_timeout]: step stopped");
        assert!(at("FAIL tests/a.test") < at("FAIL tests/b.test"));
        assert!(at("PASS tests/c.test") < ended && !stdout.contains(" passed"));
        assert!(kept.is_none(), "{stdout}");
    }

    let out = dir.path().join("tests/c.test");
    fs::remove_file(&out).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", &out).unwrap();
    let (alone, both) = (run(&["--jobs", "1"], &[]), run(&[], &[]));
    assert_eq!((both.0, &both.1), (3, &alone.1), "{}", both.3);
    assert!(both.1.contains("FAIL tests/b.test"), "{}", both.1);
}

/// A step whose engine never finishes a slice is stuck once it has run its 1 s limit and the
/// 2 s grace, whether it works on, or sleeps as a blocked engine does, since no other work
/// starved it. It says so as a timeout and an orbe bug.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock shows the run ends at the limit"
)]
fn a_test_step_that_stops_finishing_slices_ends_as_stuck_at_its_limit() {
    let dir = project("open\nstep 100ms\nexpect no diagnostics\n");
    for (hang, worked) in [(None, None), (Some("1"), Some("0.0"))] {
        let mut envs = vec![("ORBE_TEST_HANG_AT", "5ms")];
        envs.extend(hang.map(|hang| ("ORBE_TEST_HANG_SLEEPS", hang)));
        let started = std::time::Instant::now();
        let run = orbe_with_env(dir.path(), &["test", "--step-timeout", "1s"], &envs);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(8),
            "{hang:?}: the run took {:?}",
            started.elapsed()
        );
        assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
        let quiet = run
            .stdout
            .strip_prefix(
                "TIMEOUT tests/a.test:2: step 100ms\n  error[step_timeout]: step stopped responding at t=5ms after the 1s wall-time limit. It finished no 1 ms slice in ",
            )
            .and_then(|rest| rest.split_once(" s"))
            .unwrap_or_else(|| panic!("{}", run.stdout))
            .0;
        assert!(
            quiet
                .parse::<f64>()
                .is_ok_and(|quiet| (2.9..4.0).contains(&quiet)),
            "{}",
            run.stdout
        );
        if let Some(worked) = worked.filter(|_| cfg!(target_os = "linux")) {
            assert!(
                run.stdout
                    .contains(&format!("in which it worked {worked} s of processor time")),
                "{}",
                run.stdout
            );
        }
        assert!(
            run.stdout
                .contains("hint: the engine is stuck inside this step, which is an orbe bug"),
            "{}",
            run.stdout
        );
    }

    let json = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "1s", "--json"],
        &[("ORBE_TEST_HANG_AT", "5ms")],
    );
    assert_eq!(json.code, 1, "{}{}", json.stdout, json.stderr);
    let envelope = json.json();
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["error"]["code"], "step_timeout", "{envelope}");
    assert_eq!(
        envelope["error"]["at"], "tests/a.test:2: step 100ms",
        "{envelope}"
    );
}

/// A stuck step the machine starved, given a twentieth of its processor time, goes on past its
/// limit and says why. When the wait for it to work runs out, the run ends as a timeout that
/// says orbe cannot tell stuck from slow, and calls nothing an orbe bug.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_test_step_is_not_called_stuck_or_slow() {
    let dir = project("open\nstep 100ms\nexpect no diagnostics\n");
    let run = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "1s"],
        &[
            ("ORBE_TEST_HANG_AT", "5ms"),
            ("ORBE_TEST_CPU_SHARE", "5"),
            ("ORBE_TEST_STALL", "2s"),
        ],
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.starts_with(
            "TIMEOUT tests/a.test:2: step 100ms\n  error[step_timeout]: step stopped at t=5ms after the 1s wall-time limit. It finished no 1 ms slice in "
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            " of processor time, so orbe cannot tell a stuck engine from a starved one\n"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("hint: the machine is busy"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("orbe bug"), "{}", run.stdout);
    assert!(
        run.stderr
            .contains("tests/a.test:2: step 100ms: at t=5ms the step finished no 1 ms slice in ")
            && run.stderr.contains("so orbe waits up to 2 s more"),
        "{}",
        run.stderr
    );
}

/// A test file whose steps run below real time for a second or more says its speed on stderr,
/// since wall time is not a result, and its report on stdout stays the same. A fast one says
/// nothing.
#[test]
fn a_test_below_real_time_says_its_speed_on_stderr() {
    let dir = project("open\nstep 20ms\nexpect no diagnostics\n");
    let slow = orbe_with_env(dir.path(), &["test"], &[("ORBE_TEST_SLICE_WALL", "60ms")]);
    assert_eq!(slow.code, 0, "{}{}", slow.stdout, slow.stderr);
    assert_eq!(
        unhashed(&slow.stdout),
        "PASS tests/a.test (scene.jsonc)\n1 passed, 0 failed\n\
         Build scene.jsonc: not fully checked, led1 never checked, 20ms simulated\n  not checked  nano never started its sketch in the 20ms simulated\n  exercise     no test drove btn1, and no `expect` read led1.\n  orbe ...\n"
    );
    let line = slow
        .stderr
        .lines()
        .find(|line| line.starts_with("tests/a.test: ran at "))
        .unwrap_or_else(|| panic!("{}", slow.stderr));
    assert!(
        line.starts_with("tests/a.test: ran at 0.0") && line.ends_with("x real time"),
        "{line}"
    );
    let fast = orbe_with_env(dir.path(), &["test"], &[]);
    assert_eq!(fast.code, 0, "{}{}", fast.stdout, fast.stderr);
    assert_eq!(fast.stdout, slow.stdout);
    assert!(!fast.stderr.contains("real time"), "{}", fast.stderr);
    let json = orbe_with_env(
        dir.path(),
        &["test", "--json"],
        &[("ORBE_TEST_SLICE_WALL", "60ms")],
    );
    assert!(!json.stderr.contains("real time"), "{}", json.stderr);
}

/// A slow slice the machine starved past the step's limit is left to finish, and the step then
/// stops at its own limit, as one that finishes its slices does.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_slow_slice_ends_at_the_steps_own_limit() {
    let dir = project("open\nstep 100ms\nexpect no diagnostics\n");
    let run = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "1s"],
        &[("ORBE_TEST_SLICE_WALL", "3s"), ("ORBE_TEST_CPU_SHARE", "5")],
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .starts_with("TIMEOUT tests/a.test:2 (scene.jsonc): step 100ms\n")
            && run
                .stdout
                .contains(" (asked for 100ms) after the 1s wall-time limit"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("orbe bug"), "{}", run.stdout);
    assert!(!run.stdout.contains("cannot tell"), "{}", run.stdout);
}

/// A slice of 4.5 s against a 1 s limit and its 2 s grace, on a machine that gives the process
/// two fifths of its time for the first 3.3 s of the step and all of it after. The slice is
/// starved at 3 s, then works more than half its time, and needs less than 3 s of processor
/// time. It stays starved until it has worked 3 s, so it finishes and the test passes.
#[cfg(target_os = "linux")]
#[test]
fn a_starved_slice_the_machine_frees_up_is_never_called_stuck() {
    let dir = project("open\nstep 1ms\nexpect no diagnostics\n");
    let run = orbe_with_env(
        dir.path(),
        &["test", "--step-timeout", "1s"],
        &[
            ("ORBE_TEST_SLICE_WALL", "4500ms"),
            ("ORBE_TEST_CPU_SHARE", "40"),
            ("ORBE_TEST_CPU_SHARE_FOR", "3300ms"),
        ],
    );
    assert!(!run.stdout.contains("orbe bug"), "{}", run.stdout);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .contains("tests/a.test:2: step 1ms: at t=0s the step finished no 1 ms slice in "),
        "{}",
        run.stderr
    );
}

/// `blocks/uno-button-led` with a 10 kohm pull-up from 5V to D6. D6 is the comparator's `AIN0`,
/// which is on from reset, so the pull-up changes the comparator's output while the Uno's 65 ms
/// start from reset holds its counters.
#[test]
fn an_uno_with_d6_held_high_from_power_on_runs_its_test() {
    let dir = tempfile::tempdir().unwrap();
    live::common::copy_dir(
        &live::common::repo().join("blocks/uno-button-led"),
        dir.path(),
    );
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    live::common::link_parts(dir.path());
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    let text = text
        .replace(
            "    \"led1\": { \"type\": \"led-5mm\" },\n",
            "    \"led1\": { \"type\": \"led-5mm\" },\n    \"r3\": { \"type\": \"resistor-axial\", \"resistance\": \"10k\" },\n",
        )
        .replace(
            "    \"led1\": { \"on\": { \"anode\": \"bb.c26\" } },",
            "    \"r3\": { \"at\": [-90, 50, 0] },\n    \"led1\": { \"on\": { \"anode\": \"bb.c26\" } },",
        )
        .replace(
            "  \"wires\": [\n",
            "  \"wires\": [\n    [\"uno.5V\", \"r3.a\"],\n    [\"r3.b\", \"uno.D6\"],\n",
        );
    assert_eq!(text.matches("r3").count(), 4, "{text}");
    fs::write(&scene, text).unwrap();

    let run = orbe(dir.path(), &["test", "--step-timeout", "30s"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("PASS tests/button.test (scene.jsonc)"),
        "{}",
        run.stdout
    );
}

/// `stdout` with the version and hashes at the end of the verdict cut to `orbe ...`, since a
/// hash moves with every byte of the scene and its parts.
fn unhashed(stdout: &str) -> String {
    match stdout.rfind("\n  orbe ") {
        Some(at) if stdout[at + 1..].lines().count() == 1 => {
            format!("{}\n  orbe ...\n", &stdout[..at])
        }
        _ => stdout.to_string(),
    }
}
