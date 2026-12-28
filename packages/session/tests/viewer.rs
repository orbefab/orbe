//! What a viewer gets from a session: the scene message, frames that never change a result, and
//! `play`'s ticks.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use orbe_session::viewer::{self, CATCH_UP, Feed, Hands, OWED, TICK};
use orbe_session::{
    Code, Command, Data, Duration, Files, FrameState, Live, NetworkLines, PAGE_PRESS, Reading,
    Reply, Show, State,
};
use serde_json::{Value, json};

fn first_target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-button-led")
}

fn command(line: &str) -> Command {
    Command::parse(line, &first_target()).unwrap().unwrap()
}

fn opened() -> Live {
    let mut live = Live::new("t", Files::disk());
    let reply = live.run(&command("open"));
    assert!(reply.ok(), "{}", reply.text());
    live
}

const BUTTON_TEST: [&str; 8] = [
    "step 100ms",
    "expect @led1 off",
    "press @btn1",
    "step --until @led1 lit --timeout 50ms",
    "expect @nano.D13 high",
    "release @btn1",
    "step 50ms",
    "expect @led1 off",
];

#[test]
fn frames_read_after_every_slice_change_no_reply() {
    let mut watched = opened();
    let mut frames = Feed::default();
    let mut sent: Vec<Value> = Vec::new();
    let watched_replies: Vec<Reply> = BUTTON_TEST
        .iter()
        .map(|line| {
            let reply = watched.run_with(&command(line), &mut |progress| {
                sent.extend(frames.frame(
                    progress.sample().unwrap(),
                    &progress.serial(),
                    &progress.network(),
                    None,
                ));
                ControlFlow::Continue(())
            });
            sent.extend(frames.frame(
                watched.sample().unwrap(),
                &watched.serial(),
                &watched.network(),
                None,
            ));
            reply
        })
        .collect();

    let mut plain = opened();
    let plain_replies: Vec<Reply> = BUTTON_TEST
        .iter()
        .map(|line| plain.run(&command(line)))
        .collect();
    assert_eq!(watched_replies, plain_replies);
    assert!(watched_replies.iter().all(Reply::ok));

    let lit = sent
        .iter()
        .find(|frame| frame["led_a"][0].as_f64().unwrap() > 0.005)
        .expect("a frame with led1 lit");
    assert_eq!(lit["switches"][0], 1, "btn1 is held while led1 lights");
    assert_eq!(
        lit["pins"],
        json!([1, 1, 1]),
        "5V, D13 and D2 high, in the scene's channel order"
    );
    let seqs: Vec<u64> = sent.iter().map(|f| f["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");
    assert!(
        sent.len() > 150,
        "one frame per 1 ms slice: {} frames",
        sent.len()
    );
}

#[test]
fn a_frame_inside_a_step_says_stepping() {
    let mut live = opened();
    let mut frames = Feed::default();
    let mut inside = Vec::new();
    let stepped = live.run_with(&command("step 5ms"), &mut |progress| {
        inside.extend(frames.frame(
            progress.sample().unwrap(),
            &progress.serial(),
            &progress.network(),
            None,
        ));
        ControlFlow::Continue(())
    });
    assert!(stepped.ok(), "{}", stepped.text());
    assert_eq!(inside.len(), 5, "one frame per 1 ms slice");
    assert!(
        inside.iter().all(|f| f["state"] == "stepping"),
        "{inside:?}"
    );
    let after = frames.frame(
        live.sample().unwrap(),
        &live.serial(),
        &live.network(),
        None,
    );
    assert_eq!(
        after.expect("a frame once the step ends")["state"],
        "paused"
    );
}

#[test]
fn the_scene_message_names_each_channel() {
    let live = opened();
    let scene = live.scene().unwrap();
    assert_eq!(scene["type"], "scene");
    assert_eq!(scene["session"], "t");
    assert_eq!(
        scene["channels"],
        json!({
            "pins": ["@nano.5V", "@nano.D13", "@nano.D2"],
            "leds": ["@led1", "@nano.led_l", "@nano.led_pwr"],
            "switches": ["@btn1", "@nano.sw_reset"],
            "pixels": [],
            "horns": [],
        })
    );
    assert_eq!(scene["instances"][3]["name"], "btn1");
    let parts = scene["parts"].as_object().unwrap().values();
    let models: Vec<&str> = parts.filter_map(|part| part["model"].as_str()).collect();
    assert_eq!(live.model_urls().collect::<Vec<_>>(), models);
    assert!(
        scene.get("world").is_none(),
        "a scene with no world omits world"
    );
}

#[test]
fn a_frame_shows_a_press_after_it_lands_and_skips_a_repeat() {
    let mut live = opened();
    let mut frames = Feed::default();
    let first = frames
        .frame(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        )
        .unwrap();
    assert_eq!(first["switches"], json!([0, 0]));
    assert!(
        first.get("world").is_none(),
        "a scene with no world omits world"
    );
    assert!(
        first.get("serial").is_none(),
        "a Block that prints nothing omits serial"
    );
    assert!(
        frames
            .frame(
                live.sample().unwrap(),
                &live.serial(),
                &live.network(),
                None
            )
            .is_none()
    );

    assert!(live.run(&command("press @btn1")).ok());
    let at_landing = frames.frame(
        live.sample().unwrap(),
        &live.serial(),
        &live.network(),
        None,
    );
    assert!(
        at_landing.is_none(),
        "reads at t show the circuit before an input at t"
    );
    assert!(live.run(&command("step 1ms")).ok());
    let after = frames
        .frame(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        )
        .unwrap();
    assert_eq!(after["switches"], json!([1, 0]));
}

/// `10000 * (10 / light)` ohm, at most 1 Mohm.
fn ldr_ohm(light: f64) -> f64 {
    if light == 0.0 {
        1_000_000.0
    } else {
        (10_000.0 * (10.0 / light)).min(1_000_000.0)
    }
}

fn mid(light: f64) -> f64 {
    let ohm = ldr_ohm(light);
    5.0 * ohm / (10_000.0 + ohm)
}

fn pin_voltage(reply: &Reply) -> f64 {
    let Data::Got(got) = &reply.data else {
        panic!("{}", reply.text());
    };
    let Reading::Pin { v, .. } = &got.value else {
        panic!("{}", reply.text());
    };
    *v
}

fn close_to(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= 1e-8 * expected.abs()
}

fn light_divider() -> Live {
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/light-divider/scene.jsonc");
    let mut live = Live::new("t", Files::disk());
    let opened = live.run(&Command::Open(scene));
    assert!(opened.ok(), "{}", opened.text());
    live
}

#[test]
fn the_scene_message_describes_each_declared_quantity() {
    let live = light_divider();
    let scene = live.scene().unwrap();
    assert_eq!(
        scene["world"],
        json!([{
            "name": "light",
            "unit": "lx",
            "min": 0.0,
            "max": 100_000.0,
            "start": 300.0,
            "scale": { "kind": "log" },
        }])
    );
}

#[test]
fn a_paused_set_shows_on_the_next_frame_and_moves_the_divider_once_time_runs() {
    let mut live = light_divider();
    let mut frames = Feed::default();
    let first = frames
        .frame(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        )
        .unwrap();
    assert_eq!(first["world"], json!([300.0]));
    let before = live.run(&command("get @ldr.a"));
    assert!(
        close_to(pin_voltage(&before), mid(300.0)),
        "mid {} at 300 lx",
        pin_voltage(&before)
    );

    let set = live.run(&command("set light 50"));
    assert!(set.ok(), "{}", set.text());
    let paused = frames
        .frame(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        )
        .expect("a paused set sends a frame");
    assert_eq!(
        (paused["state"].as_str(), &paused["world"]),
        (Some("paused"), &json!([50.0]))
    );

    let stepped = live.run(&command("step 1ms"));
    assert!(stepped.ok(), "{}", stepped.text());
    let after = frames
        .frame(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        )
        .unwrap();
    assert_eq!(after["world"], json!([50.0]));
    let got = live.run(&command("get @ldr.a"));
    assert!(
        close_to(pin_voltage(&got), mid(50.0)),
        "mid {} at 50 lx, want {}",
        pin_voltage(&got),
        mid(50.0)
    );
}

#[test]
fn a_change_the_scene_schedules_shows_only_once_time_reaches_it() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/light-divider");
    for file in ["ldr.jsonc", "resistor.jsonc", "source.jsonc"] {
        std::fs::copy(fixture.join(file), dir.path().join(file)).unwrap();
    }
    let scene = std::fs::read_to_string(fixture.join("scene.jsonc"))
        .unwrap()
        .replace(
            r#""light": 300"#,
            r#""light": { "initial": 300, "steps": [{ "at": "2ms", "to": 0 }] }"#,
        );
    std::fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    let mut live = Live::new("t", Files::disk());
    let opened = live.run(&Command::Open(dir.path().join("scene.jsonc")));
    assert!(opened.ok(), "{}", opened.text());

    let mut world = Vec::new();
    for step in ["1ms", "500us", "1ms"] {
        assert!(live.run(&command(&format!("step {step}"))).ok());
        let mut frames = Feed::default();
        world.push(
            frames
                .frame(
                    live.sample().unwrap(),
                    &live.serial(),
                    &live.network(),
                    None,
                )
                .unwrap()["world"]
                .clone(),
        );
    }
    assert_eq!(world, [json!([300.0]), json!([300.0]), json!([0.0])]);
}

#[test]
fn play_ticks_until_pause() {
    let mut live = opened();
    let played = live.run(&Command::Play);
    assert!(played.ok(), "{}", played.text());
    assert_eq!(played.state, State::Playing);
    assert_eq!(played.text(), "playing from t=0s");
    assert!(live.tick(TICK).is_some());
    assert!(live.tick(TICK).is_some());
    let paused = live.run(&Command::Pause);
    assert_eq!((paused.t_ps, paused.state), (32_000_000_000, State::Paused));
    assert!(
        paused.text().starts_with("t=32ms (from 0s)"),
        "{}",
        paused.text()
    );
    assert_eq!(paused.json()["data"]["playing"], false);
    assert!(live.tick(TICK).is_none(), "a paused session does not tick");
    assert_eq!(live.sample().unwrap().t_ps, 32_000_000_000);
}

#[test]
fn a_refused_step_leaves_play_running() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    assert!(live.tick(TICK).is_some());
    for (line, code) in [
        ("step 10000s", Code::PastStop),
        ("step --until @nope off", Code::UnknownRef),
    ] {
        let refused = live.run(&command(line));
        assert_eq!(refused.error.unwrap().code, code, "{line}");
        assert_eq!(
            (refused.t_ps, refused.state),
            (16_000_000_000, State::Playing),
            "{line} takes no time and leaves play running"
        );
    }
    assert!(live.tick(TICK).is_some());
}

#[test]
fn pause_lists_what_play_ran_and_step_lists_only_its_own() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    assert!(live.run(&command("press @btn1")).ok());
    for _ in 0..5 {
        assert!(live.tick(TICK).is_some());
    }
    let paused = live.run(&Command::Pause);
    assert!(paused.ok(), "{}", paused.text());
    let text = paused.text();
    assert!(text.starts_with("t=80ms (from 0s)\n"), "{text}");
    assert!(text.contains("nano.D13 1 (now high)"), "{text}");
    assert!(text.contains(" led1 lit"), "{text}");
    assert_eq!(paused.json()["data"]["playing"], false);
    assert_eq!(paused.json()["data"]["from_ms"], 0.0);
    let stepped = live.run(&command("step 1ms"));
    assert!(stepped.ok(), "{}", stepped.text());
    let stepped_text = stepped.text();
    assert!(
        stepped_text.starts_with("t=81ms (from 80ms)\n"),
        "{stepped_text}"
    );
    let own: Vec<_> = stepped_text
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("  brightness "))
        .collect();
    assert!(
        own.is_empty(),
        "a step lists only its own changes: {stepped_text}"
    );
    let again = live.run(&command("step 1ms"));
    let again_text = again.text();
    let changes: Vec<_> = again_text
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("  brightness "))
        .collect();
    assert!(
        changes.is_empty(),
        "each change is listed once: {again_text}"
    );
    assert!(
        again_text.starts_with("t=82ms (from 81ms)\n"),
        "{again_text}"
    );
}

/// Press during `play`, let the LED light, then release so the next `step` has a change of its own.
/// Five ticks of 16 ms outlast the Nano's 66 ms start from power-on.
fn play_until_lit(live: &mut Live) {
    assert!(live.run(&Command::Play).ok());
    assert!(live.run(&command("press @btn1")).ok());
    for _ in 0..5 {
        assert!(live.tick(TICK).is_some());
    }
    assert!(live.run(&command("release @btn1")).ok());
}

fn assert_play_then_step(reply: &Reply) {
    let text = reply.text();
    assert!(text.starts_with("t=90ms (from 0s)\n"), "{text}");
    assert!(text.contains("led1 lit"), "{text}");
    assert!(
        text.lines()
            .any(|line| line.starts_with("  edges ") && line.contains("nano.D2 ")),
        "{text}"
    );
    // Edges list apart from the other changes, so their order shows in their times.
    let body = reply.json_with(&Show {
        edges: Some(Vec::new()),
        art: false,
    });
    assert_eq!(body["data"]["from_ms"], 0.0);
    assert!(body["data"].get("playing").is_none(), "{body}");
    let edges = body["data"]["edges"].as_array().unwrap();
    // The button bounces, so the press is its first rise and the release its last fall.
    let edge = |level: &str| {
        let mut at = (edges.iter())
            .filter(|e| e["refs"][0] == "nano.D2" && e["level"] == level)
            .map(|e| e["at_ms"].as_f64().unwrap());
        let found = if level == "high" {
            at.next()
        } else {
            at.next_back()
        };
        found.unwrap_or_else(|| panic!("D2 {level} missing: {edges:?}"))
    };
    let changes = body["data"]["changes"].as_array().unwrap();
    let lit = changes
        .iter()
        .find(|c| c["kind"] == "led" && c["refs"][0] == "led1" && c["state"] == "lit")
        .unwrap_or_else(|| panic!("led1 lit missing: {changes:?}"))["by_ms"]
        .as_f64()
        .unwrap();
    let (high, low) = (edge("high"), edge("low"));
    assert!(high < lit && lit < low, "{high} {lit} {low}");
    // JSON gives a change's brightness in full. Only text rounds it.
    assert!(
        changes.iter().filter(|c| c["kind"] == "led").any(|change| {
            let brightness = change["brightness"].as_f64().unwrap();
            let rounded: f64 = format!("{brightness:.2e}").parse().unwrap();
            brightness != rounded
        }),
        "{changes:?}"
    );
}

#[test]
fn a_step_after_play_lists_plays_changes_then_its_own_and_pause_is_clear() {
    let mut live = opened();
    play_until_lit(&mut live);
    let stepped = live.run(&command("step 10ms"));
    assert!(stepped.ok(), "{}", stepped.text());
    assert_play_then_step(&stepped);
    let paused = live.run(&Command::Pause);
    assert!(paused.ok(), "{}", paused.text());
    assert!(
        paused.text().starts_with("paused at t="),
        "{}",
        paused.text()
    );
    assert!(!paused.text().contains("(from "), "{}", paused.text());
    assert!(!paused.text().contains("led1"), "{}", paused.text());
    assert_eq!(paused.json()["data"], json!({ "playing": false }));
}

#[test]
fn a_viewer_pause_leaves_plays_changes_for_the_next_step() {
    let mut live = opened();
    let (played, _) = viewer::answer(&mut live, r#"{"id": 1, "cmd": "play"}"#);
    assert_eq!(played.json()["data"], json!({ "playing": true }));
    let (pressed, _) = viewer::answer(&mut live, r#"{"id": 2, "cmd": "press", "ref": "@btn1"}"#);
    assert!(pressed.ok(), "{}", pressed.text());
    for _ in 0..5 {
        assert!(live.tick(TICK).is_some());
    }
    let (paused, _) = viewer::answer(&mut live, r#"{"id": 3, "cmd": "pause"}"#);
    assert_eq!(paused.text(), "paused at t=80ms");
    assert_eq!(paused.json()["data"], json!({ "playing": false }));
    assert!(live.run(&command("release @btn1")).ok());
    let stepped = live.run(&command("step 10ms"));
    assert!(stepped.ok(), "{}", stepped.text());
    assert_play_then_step(&stepped);
}

/// Presses and releases `@btn1` from the page with `held` between, and gives where each landed.
fn page_click(live: &mut Live, held: &str) -> [u64; 2] {
    ["press", "release"].map(|cmd| {
        if cmd == "release" && held != "0s" {
            assert!(live.run(&command(&format!("step {held}"))).ok());
        }
        let text = json!({ "id": 1, "cmd": cmd, "ref": "@btn1" }).to_string();
        let (reply, _) = viewer::answer(live, &text);
        let Data::Landed { landed_ps, .. } = reply.data else {
            panic!("{}", reply.text())
        };
        landed_ps
    })
}

#[test]
fn a_quick_click_on_the_page_holds_80_ms_and_a_longer_one_as_long_as_it_was() {
    let mut live = opened();
    assert!(live.run(&command("step 100ms")).ok());
    for held in ["0s", "1ms", "10ms"] {
        let [down, up] = page_click(&mut live, held);
        assert_eq!(up - down, PAGE_PRESS.as_ps(), "{held}");
        // The sketch sees it, and the light goes out after it.
        assert!(live.run(&command("step 40ms")).ok());
        assert!(live.run(&command("expect @led1 lit")).ok(), "{held}");
        assert!(live.run(&command("step 200ms")).ok());
        assert!(live.run(&command("expect @led1 off")).ok(), "{held}");
    }
    let [down, up] = page_click(&mut live, "100ms");
    assert_eq!(up - down, Duration::from_ms(100).as_ps());
    // The CLI's own release lands when it is sent.
    assert!(live.run(&command("step 200ms")).ok());
    assert!(live.run(&command("press @btn1")).ok());
    assert!(live.run(&command("step 5ms")).ok());
    assert!(live.run(&command("release @btn1")).ok());
    assert!(live.run(&command("step 40ms")).ok());
    assert!(live.run(&command("expect @led1 off")).ok());
}

/// Clicks that come faster than a sketch can see line up, and each opens the button as long as it
/// holds it. A hold after them stays, and letting go of it ends released.
#[test]
fn quick_clicks_on_the_page_line_up_and_the_last_one_decides() {
    let mut live = opened();
    assert!(live.run(&command("step 100ms")).ok());
    let start = live.sample().unwrap().t_ps;
    let clicks = [(); 3].map(|()| {
        let landed = page_click(&mut live, "10ms");
        assert!(live.run(&command("step 10ms")).ok());
        landed
    });
    assert!(clicks[0][0] <= start + 1, "the first lands at once");
    let landed = clicks.as_flattened();
    for pair in landed.windows(2) {
        assert_eq!(pair[1] - pair[0], PAGE_PRESS.as_ps(), "{landed:?}");
    }
    let page = |live: &mut Live, cmd: &str| {
        let text = json!({ "id": 1, "cmd": cmd, "ref": "@btn1" }).to_string();
        assert!(viewer::answer(live, &text).0.ok(), "{cmd}");
    };
    page(&mut live, "press");
    assert!(live.run(&command("step 1s")).ok());
    assert_eq!(live.sample().unwrap().switches[0], 1);
    page(&mut live, "release");
    assert!(live.run(&command("step 100ms")).ok());
    assert_eq!(live.sample().unwrap().switches[0], 0);
}

/// A sketch that debounces for 50 ms with a `delay(10)` in its loop counts each quick click,
/// wherever in its loop the first one lands.
#[test]
fn a_debounce_read_every_10_ms_counts_each_quick_click() {
    for phase in ["1ms", "4ms", "7ms", "10ms"] {
        let mut live = opened();
        for _ in 0..3 {
            page_click(&mut live, "0s");
        }
        assert!(live.run(&command(&format!("step {phase}"))).ok());
        let (mut clicks, mut state, mut last, mut since) = (0, false, false, 0);
        for pass in 0..60 {
            let now = live.run(&command("expect @nano.D2 high")).ok();
            if now != last {
                since = pass;
            }
            // Five passes are 50 ms, and the sketch waits for more than that.
            if pass - since > 5 && now != state {
                state = now;
                clicks += u32::from(now);
            }
            last = now;
            assert!(live.run(&command("step 10ms")).ok());
        }
        assert_eq!(clicks, 3, "{phase}");
    }
}

/// A page that goes while its click still waits its turn lets go after that click.
#[test]
fn a_page_that_leaves_with_a_click_waiting_still_clicks() {
    let mut live = opened();
    let mut hands = Hands::default();
    let mut landed = Vec::new();
    for cmd in ["press", "release", "press"] {
        let text = json!({ "id": 1, "cmd": cmd, "ref": "@btn1" }).to_string();
        landed.push(hands.answer(&mut live, 7, &text).0);
    }
    landed.extend(hands.left(&mut live, 7));
    let landed: Vec<u64> = (landed.iter())
        .map(|reply| match reply.data {
            Data::Landed { landed_ps, .. } => landed_ps,
            _ => panic!("{}", reply.text()),
        })
        .collect();
    assert_eq!(landed.len(), 4);
    assert_eq!(landed[3] - landed[2], PAGE_PRESS.as_ps());
}

/// A click just before the session's stop still lets go.
#[test]
fn a_quick_click_at_the_stop_lets_go_at_once() {
    let mut live = Live::new("t", Files::disk());
    live.stop_at(Some((Duration::from_ms(80), "ORBE_TEST_STOP".into())));
    assert!(live.run(&command("open")).ok());
    assert!(live.run(&command("step 50ms")).ok());
    let [down, up] = page_click(&mut live, "10ms");
    assert!(up - down <= Duration::from_ms(10).as_ps(), "{down} {up}");
}

#[test]
fn a_step_refused_at_the_stop_lists_what_play_ran() {
    let mut live = Live::new("t", Files::disk());
    live.stop_at(Some((Duration::from_ms(80), "ORBE_TEST_STOP".into())));
    assert!(live.run(&command("open")).ok());
    assert!(live.run(&Command::Play).ok());
    assert!(live.run(&command("press @btn1")).ok());
    while live.tick(TICK).is_some() {}
    let ended = live.run(&command("step 1ms"));
    assert_eq!(ended.error.as_ref().unwrap().code, Code::Ended);
    let text = ended.text();
    assert!(text.starts_with("t=80ms (from 0s)\n"), "{text}");
    assert!(text.contains(" led1 lit"), "{text}");
    let again = live.run(&command("step 1ms"));
    assert_eq!(
        again.text(),
        "error[ended]: the session reached its 80ms stop\n  hint: run `open` to start again"
    );
}

#[test]
fn play_ends_at_the_stop() {
    let mut live = Live::new("t", Files::disk());
    live.stop_at(Some((Duration::from_ms(40), "ORBE_TEST_STOP".into())));
    assert!(live.run(&command("open")).ok());
    assert!(live.run(&Command::Play).ok());
    let mut ticks = 0;
    while live.tick(TICK).is_some() {
        ticks += 1;
    }
    assert_eq!(ticks, 2, "16 ms, 32 ms, then the stop at 40 ms ends play");
    let sample = live.sample().unwrap();
    assert_eq!(
        (sample.t_ps, sample.state),
        (40_000_000_000, FrameState::Stopped)
    );
    let again = live.run(&Command::Play);
    assert_eq!(again.error.unwrap().code, Code::Ended);
}

#[test]
fn a_test_file_refuses_play() {
    let file = first_target().join("tests/play.test");
    let report = orbe_session::test::run(Files::disk(), &file, "open\nplay\n", &first_target());
    let failed = report.failure().unwrap();
    assert_eq!(failed.text, "play");
    let error = failed.reply.error.as_ref().unwrap();
    assert_eq!(error.code, Code::Usage);
    assert_eq!(error.hint, "advance time with `step`, such as `step 100ms`");
}

#[test]
fn an_open_restarts_the_feed_with_its_scene() {
    let mut live = opened();
    let mut feed = Feed::default();
    feed.join(&live);
    let reopened = live.run(&command("open"));
    let after = feed.after(&live, &reopened);
    let types: Vec<&str> = after.iter().map(|m| m["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["scene", "frame"]);
}

#[test]
fn a_tick_runs_at_most_one_tick_and_its_catch_up_and_says_its_pace() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    let pace = live.tick(TICK * 2).unwrap();
    assert_eq!(live.sample().unwrap().t_ps, 20_000_000_000);
    assert_eq!(pace.ratio, 0.625);
    let pace = live.tick(TICK / 2).unwrap();
    assert_eq!(live.sample().unwrap().t_ps, 40_000_000_000);
    assert_eq!(pace.ratio, 2.5);
    let pace = live.tick(TICK).unwrap();
    assert_eq!(live.sample().unwrap().t_ps, 56_000_000_000);
    assert_eq!(pace.ratio, 1.0);
    let mut feed = Feed::default();
    let frame = feed.now(&live, Some(pace)).into_iter().next().unwrap();
    assert_eq!(frame["ratio"].as_f64(), Some(1.0));
    assert!(frame.get("speed").is_none(), "{frame}");
}

/// The session's time, in picoseconds.
fn now_ps(live: &Live) -> u64 {
    live.sample().unwrap().t_ps
}

fn ps(wall: std::time::Duration) -> u64 {
    wall.as_nanos() as u64 * 1000
}

/// Plays `live` through ticks `wall` apart, and checks after each that play never ran ahead
/// of the wall time since it began, and that no tick ran more than one tick and its catch-up.
/// Returns the simulated time over the wall time.
fn play_through(live: &mut Live, walls: impl IntoIterator<Item = std::time::Duration>) -> f64 {
    let start = now_ps(live);
    let mut walled = 0;
    for wall in walls {
        let before = now_ps(live);
        assert!(live.tick(wall).is_some(), "play ended");
        walled += ps(wall);
        let after = now_ps(live);
        assert!(
            after - before <= ps(TICK + CATCH_UP),
            "one tick ran {}",
            after - before
        );
        assert!(
            after - start <= walled,
            "{} ps ahead of real time",
            after - start - walled
        );
    }
    (now_ps(live) - start) as f64 / walled as f64
}

#[test]
fn a_late_tick_is_made_up_so_play_keeps_real_time() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    // Ticks that each wake 1 ms late, as on a busy machine, lose nothing.
    let ms = std::time::Duration::from_millis;
    let rate = play_through(&mut live, std::iter::repeat_n(ms(17), 59));
    assert_eq!(rate, 1.0);
    assert_eq!(now_ps(&live), ps(ms(17 * 59)));
    // A tick 30 ms late runs one tick and its catch-up, and the next seven on time make up the
    // rest, so play is back at the wall time.
    let at = now_ps(&live);
    let walls = std::iter::once(ms(46)).chain(std::iter::repeat_n(TICK, 7));
    let rate = play_through(&mut live, walls);
    assert_eq!(rate, 1.0);
    assert_eq!(now_ps(&live) - at, ps(ms(46 + 7 * 16)));
}

#[test]
fn a_slow_engine_plays_in_slow_motion_and_never_past_real_time() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    let ms = std::time::Duration::from_millis;
    // An engine that takes 2.5 times the simulated time it runs: each tick comes as late as
    // the one before took. Play settles at one tick and its catch-up every 2.5 times as long,
    // 0.4x.
    let mut wall = TICK;
    let start = now_ps(&live);
    let mut walled = 0;
    for _ in 0..50 {
        let before = now_ps(&live);
        assert!(live.tick(wall).is_some());
        walled += ps(wall);
        let ran = now_ps(&live) - before;
        assert!(ran <= ps(TICK + CATCH_UP), "one tick ran {ran}");
        assert!(now_ps(&live) - start <= walled);
        wall = std::time::Duration::from_nanos(ran / 1000 * 5 / 2);
    }
    assert_eq!(ps(wall), ps(TICK + CATCH_UP) * 5 / 2);
    // A stall of a second makes up only `OWED` of it after the tick it delays, then play is on
    // time again.
    let at = now_ps(&live);
    let stall = ms(1000);
    let ticks = 40;
    let rate = play_through(
        &mut live,
        std::iter::once(stall).chain(std::iter::repeat_n(TICK, ticks)),
    );
    assert!(rate < 0.5, "{rate}");
    assert_eq!(
        now_ps(&live) - at,
        ps(TICK + CATCH_UP) + ps(OWED) + ps(TICK) * ticks as u64
    );
    // Uneven ticks, some quick and some late, never pass real time.
    play_through(
        &mut live,
        [3, 40, 1, 1, 90, 16, 16, 2, 30, 0, 16, 120, 5, 5, 5, 5]
            .into_iter()
            .cycle()
            .take(200)
            .map(ms),
    );
}

/// A tick broken off goes on in the next calls, so a viewer gets what whole ticks give it, frame by
/// frame, past a press and up to the stop. Only wall time goes by.
#[test]
fn a_tick_broken_off_goes_on_with_the_next_call_and_loses_nothing() {
    let playing = || {
        let mut live = Live::new("t", Files::disk());
        live.stop_at(Some((Duration::from_ms(200), "ORBE_TEST_STOP".into())));
        assert!(live.run(&command("open")).ok());
        assert!(live.run(&Command::Play).ok());
        live
    };
    let (mut whole, mut parts) = (playing(), playing());
    let (mut of_whole, mut of_parts) = (Feed::default(), Feed::default());
    let mut broken_off = 0;
    for (tick, ms) in [16, 40, 16, 17, 100, 3, 16].into_iter().cycle().enumerate() {
        if !whole.playing() {
            break;
        }
        let mut wall = std::time::Duration::from_millis(ms);
        let pace = whole.tick(wall);
        let wanted = of_whole.now(&whole, pace);
        let pace = loop {
            let mut slices = 0;
            let pace = parts.tick_with(std::mem::take(&mut wall), &mut |_| {
                slices += 1;
                if slices < 3 {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            });
            if pace.is_some() || !parts.playing() {
                break pace;
            }
            broken_off += 1;
        };
        assert_eq!(of_parts.now(&parts, pace), wanted, "tick {tick}");
        if tick == 2 {
            for live in [&mut whole, &mut parts] {
                assert!(live.run(&command("press @btn1")).ok());
            }
        }
    }
    assert!(broken_off > 40, "{broken_off}");
    assert!(!parts.playing(), "the stop ends play");
    let ended = [&mut whole, &mut parts].map(|live| live.run(&command("step 1ms")).text());
    assert!(ended[0].contains(" led1 lit"), "{}", ended[0]);
    assert_eq!(ended[0], ended[1]);
}

/// A command in the middle of a tick shows what it did at once and leaves every mean alone. Each
/// tick's own frame is then the one a session that sent nothing in between gives.
#[test]
fn a_command_in_the_middle_of_a_tick_changes_no_mean() {
    const WALL: std::time::Duration = std::time::Duration::from_millis(16);
    let fade = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-led-fade");
    let playing = || {
        let mut live = Live::new("t", Files::disk());
        let open = Command::parse("open", &fade).unwrap().unwrap();
        assert!(live.run(&open).ok());
        let mut feed = Feed::default();
        feed.join(&live);
        for text in [r#"{"cmd": "currents", "on": true}"#, r#"{"cmd": "play"}"#] {
            let (reply, _) = viewer::answer(&mut live, text);
            feed.after(&live, &reply);
        }
        (live, feed)
    };
    // One slice of the tick, or all that is left of it.
    let run = |live: &mut Live, wall, whole: bool| {
        live.tick_with(wall, &mut |_| match whole {
            true => ControlFlow::Continue(()),
            false => ControlFlow::Break(()),
        })
    };
    let ((mut quiet, mut of_quiet), (mut asked, mut of_asked)) = (playing(), playing());
    let (mut shown, mut between) = (Value::Null, 0);
    for tick in 0..60 {
        for slice in 0..5 {
            let wall = if slice == 0 { WALL } else { Default::default() };
            let text = match (tick, slice) {
                (40, 2) => r#"{"cmd": "press", "ref": "@nano.sw_reset"}"#,
                (50, 2) => r#"{"cmd": "release", "ref": "@nano.sw_reset"}"#,
                _ => r#"{"cmd": "get", "ref": "@led1"}"#,
            };
            for live in [&mut quiet, &mut asked] {
                assert!(run(live, wall, false).is_none());
            }
            assert!(viewer::answer(&mut quiet, text).0.ok());
            let (reply, _) = viewer::answer(&mut asked, text);
            let sent = of_asked.after(&asked, &reply);
            if (tick, slice) == (40, 3) {
                assert!(sent[0]["switches"].as_array().unwrap().contains(&json!(1)));
                assert_eq!(sent[0]["t_ps"], json!(asked.sample().unwrap().t_ps));
            }
            for frame in sent {
                between += 1;
                assert!(frame.get("currents").is_none(), "tick {tick}: {frame}");
                if tick > 0 {
                    assert_eq!(frame["led_a"], shown, "tick {tick}");
                }
            }
        }
        let mut ends =
            [(&mut quiet, &mut of_quiet), (&mut asked, &mut of_asked)].map(|(live, feed)| {
                let pace = run(live, Default::default(), true);
                assert!(pace.is_some());
                feed.now(live, pace).remove(0)
            });
        for frame in &mut ends {
            frame["seq"].take();
        }
        assert_eq!(ends[1], ends[0], "tick {tick}");
        shown = ends[1]["led_a"].take();
    }
    assert!(between > 20, "{between}");

    // A pause ends the tick there, so its frame gives the means of the part that ran.
    let (mut live, mut feed) = playing();
    for _ in 0..30 {
        let pace = run(&mut live, WALL, true);
        feed.now(&live, pace);
    }
    run(&mut live, WALL, false);
    let (reply, _) = viewer::answer(&mut live, r#"{"cmd": "pause"}"#);
    let paused = feed.after(&live, &reply).remove(0);
    let over_ps = paused["currents"]["over_ps"].as_u64().unwrap();
    assert!((1..2_000_000_000).contains(&over_ps), "{over_ps}");
}

#[test]
fn time_owed_does_not_carry_past_a_pause() {
    let mut live = opened();
    assert!(live.run(&Command::Play).ok());
    assert!(live.tick(std::time::Duration::from_millis(500)).is_some());
    assert!(live.run(&Command::Pause).ok());
    assert!(live.run(&Command::Play).ok());
    let before = now_ps(&live);
    assert!(live.tick(TICK).is_some());
    assert_eq!(now_ps(&live) - before, ps(TICK));
}

/// Each catalog part's files by `<id>/<path>`.
fn catalog() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), out);
            } else {
                out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    walk(&first_target().join("../../parts"), "", &mut files);
    files
}

/// An LED on the Nano's 5 V through 47 ohm, too little for it, which `accept` accepts or not, run for 100 ms.
fn burning(accept: &str) -> Live {
    let own = |path: &str| {
        (
            format!("lamp/{path}"),
            std::fs::read(first_target().join(path)).unwrap(),
        )
    };
    let scene = format!(
        r#"{{
      "format": 4,
      "parts": {{
        "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
        "usb": {{ "type": "usb-cable-mini-b" }},
        "led1": {{ "type": "led-5mm"{accept} }},
        "r1": {{ "type": "resistor-axial", "resistance": "47" }},
      }},
      "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
      "wires": [["r1.a", "nano.5V"], ["r1.b", "led1.anode"], ["led1.cathode", "nano.GND"]],
    }}"#
    );
    let files = Files::memory([
        own("block.jsonc"),
        own("build/button.ino.hex"),
        ("lamp/scene.jsonc".to_string(), scene.into_bytes()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    let open = live.run(&Command::Open(PathBuf::from("lamp/scene.jsonc")));
    assert!(open.ok(), "{}", open.text());
    let step = live.run(&command("step 100ms"));
    assert!(step.ok(), "{}", step.text());
    live
}

#[test]
fn a_warning_the_scene_accepts_is_never_the_one_a_frame_names() {
    let accept = |code: &str, pin: &str| {
        format!(r#"{{ "warning": "{code}", "pin": "{pin}", "why": "it burns on purpose" }}"#)
    };
    let live = burning(&format!(
        r#", "accept": [{}, {}]"#,
        accept("rating.current", "i"),
        accept("rating.power", "p"),
    ));
    let frame = Feed::default().now(&live, None).into_iter().next().unwrap();
    assert!(frame["diagnostics"].as_u64().unwrap() >= 1);
    assert!(frame.get("warning").is_none(), "{frame}");
}

/// A Nano driving a 1e300 F capacitor from D13 faults as it opens. Its frame says `faulted` and
/// carries the fault as `snapshot` prints it, and a session that runs has no fault in its frame.
#[test]
fn a_faulted_session_s_frame_carries_the_fault() {
    let own = |path: &str| {
        (
            path.to_string(),
            std::fs::read(first_target().join(path)).unwrap(),
        )
    };
    let scene = r#"{
      "format": 4,
      "parts": {
        "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "c1": { "type": "capacitor-ceramic-disc", "capacitance": "1e300" },
      },
      "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
      "wires": [["c1.a", "nano.D13"], ["c1.b", "nano.GND"]],
    }"#;
    let files = Files::memory([
        own("block.jsonc"),
        own("build/button.ino.hex"),
        ("scene.jsonc".to_string(), scene.as_bytes().to_vec()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    let open = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(open.ok(), "{}", open.text());
    let snapshot = live.run(&command("snapshot")).text();
    let frame = Feed::default().now(&live, None).into_iter().next().unwrap();
    let fault = frame["fault"].as_str().expect("a fault in the frame");
    assert_eq!(frame["state"], "faulted");
    assert!(fault.starts_with("error["), "{fault}");
    let (diagnostic, hint) = fault.split_once("\n  hint: ").expect("a hint");
    assert!(
        snapshot.contains(diagnostic),
        "{diagnostic}\nis not in\n{snapshot}"
    );
    // The hint is the one the terminal prints for a command the fault refuses.
    assert_eq!(
        hint,
        "run `orbe get` to see the diagnostics, fix the scene or firmware, then run `orbe open` again"
    );

    let running = Feed::default()
        .now(&opened(), None)
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(running["state"], "paused");
    assert!(running.get("fault").is_none(), "{running}");
}

/// A frame taken inside a step reads `stepping`, but the slice that ends the session reports the
/// state it left, so a viewer never shows a stopped or faulted session as still stepping.
#[test]
fn a_step_s_last_frame_reports_the_stop_it_reached() {
    let mut live = Live::new("t", Files::disk());
    live.stop_at(Some((Duration::from_ms(40), "ORBE_TEST_STOP".into())));
    assert!(live.run(&command("open")).ok());
    let mut states = Vec::new();
    let reply = live.run_with(&command("step 40ms"), &mut |progress| {
        states.push(progress.sample().unwrap().state);
        ControlFlow::Continue(())
    });
    assert!(reply.ok(), "{}", reply.text());
    assert!(states.len() > 1, "{states:?}");
    assert!(
        states[..states.len() - 1]
            .iter()
            .all(|state| *state == FrameState::Stepping),
        "{states:?}"
    );
    assert_eq!(states.last(), Some(&FrameState::Stopped), "{states:?}");
}

fn comparator() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-light-comparator")
}

fn parse_at(line: &str, root: &Path) -> Command {
    Command::parse(line, root).unwrap().unwrap()
}

/// Appends a frame's serial onto `text`. `replace` starts the text over.
fn take_serial(text: &mut String, end: &mut usize, frame: &Value) {
    let Some(serial) = frame.get("serial").map(|ports| &ports[0]) else {
        return;
    };
    let from = serial["from"].as_u64().unwrap() as usize;
    let piece = serial["text"].as_str().unwrap();
    if serial.get("replace").is_some() {
        assert_eq!(serial["replace"], true, "{serial}");
        *text = piece.to_string();
        *end = from + piece.len();
        return;
    }
    assert_eq!(from, *end, "each new byte arrives once, in order: {serial}");
    text.push_str(piece);
    *end = from + piece.len();
}

#[test]
fn a_comparator_s_serial_reaches_each_frame_once_and_in_order() {
    let root = comparator();
    let mut live = Live::new("t", Files::disk());
    let mut feed = Feed::default();
    let mut frames = Vec::new();
    let opened = live.run(&parse_at("open", &root));
    assert!(opened.ok(), "{}", opened.text());
    frames.extend(feed.after(&live, &opened));

    for line in [
        "step 116ms",
        "set light 10",
        "step --until @led1 lit --timeout 100ms",
        "step 50ms",
        "set light 300",
        "step --until @led1 off --timeout 100ms",
        "step 50ms",
    ] {
        let reply = live.run_with(&parse_at(line, &root), &mut |progress| {
            frames.extend(feed.burst(
                progress.sample().unwrap(),
                &progress.serial(),
                &progress.network(),
                None,
            ));
            ControlFlow::Continue(())
        });
        assert!(reply.ok(), "{line}: {}", reply.text());
        frames.extend(feed.burst(
            live.sample().unwrap(),
            &live.serial(),
            &live.network(),
            None,
        ));
    }

    let mut text = String::new();
    let mut end = 0;
    for frame in &frames {
        assert!(
            frame
                .get("serial")
                .and_then(|serial| serial[0].get("replace"))
                .is_none(),
            "an append-only run does not replace: {frame}"
        );
        take_serial(&mut text, &mut end, frame);
    }
    assert_eq!(text, live.serial()[0].text);
    assert_eq!(text.matches("light 1").count(), 1, "{text:?}");
    assert_eq!(text.matches("dark 2").count(), 1, "{text:?}");
    assert_eq!(text.matches("light 3").count(), 1, "{text:?}");
    let light = text.find("light 1").unwrap();
    let dark = text.find("dark 2").unwrap();
    let again = text.find("light 3").unwrap();
    assert!(light < dark && dark < again, "{text:?}");

    let reopened = live.run(&parse_at("open", &root));
    assert!(reopened.ok(), "{}", reopened.text());
    let mut fresh_frames = feed.after(&live, &reopened);
    let opening = fresh_frames
        .iter()
        .find(|frame| frame["type"] == "frame")
        .unwrap();
    assert_eq!(opening["serial"][0]["replace"], true, "{opening}");
    assert!(
        !opening["serial"][0]["text"]
            .as_str()
            .unwrap()
            .contains("dark"),
        "{opening}"
    );

    let stepped = live.run_with(&parse_at("step 116ms", &root), &mut |progress| {
        fresh_frames.extend(feed.burst(
            progress.sample().unwrap(),
            &progress.serial(),
            &progress.network(),
            None,
        ));
        ControlFlow::Continue(())
    });
    assert!(stepped.ok(), "{}", stepped.text());
    fresh_frames.extend(feed.burst(
        live.sample().unwrap(),
        &live.serial(),
        &live.network(),
        None,
    ));

    let mut fresh = String::new();
    let mut at = 0;
    for frame in &fresh_frames {
        take_serial(&mut fresh, &mut at, frame);
    }
    assert_eq!(fresh, live.serial()[0].text);
    assert!(fresh.contains("light 1"), "{fresh:?}");
    assert!(!fresh.contains("dark"), "{fresh:?}");
}

/// A viewer that joins after the log already exists, and one that joins again, both see that
/// log. A short log is the whole text. A longer one is its tail, and says what was left out.
#[test]
fn a_second_viewer_joins_mid_run_and_sees_the_current_log() {
    let root = comparator();
    let mut live = Live::new("t", Files::disk());
    let opened = live.run(&parse_at("open", &root));
    assert!(opened.ok(), "{}", opened.text());
    let stepped = live.run(&parse_at("step 80ms", &root));
    assert!(stepped.ok(), "{}", stepped.text());
    let log = live.serial()[0].text.to_string();
    assert!(log.contains("light"), "{log:?}");

    let mut feed = Feed::default();
    let first = feed.join(&live);
    let second = feed.join(&live);
    for joined in [&first, &second] {
        let frame = joined
            .iter()
            .find(|message| message["type"] == "frame")
            .expect("a joiner gets a frame");
        let serial = &frame["serial"][0];
        let text = serial["text"].as_str().unwrap();
        assert_eq!(serial["replace"], true, "{serial}");
        assert!(log.ends_with(text), "{serial}");
        assert_eq!(
            serial["from"].as_u64().unwrap() as usize + text.len(),
            log.len(),
            "{serial}"
        );
        assert!(text.contains("light"), "{serial}");
        assert_eq!(text, log);
        assert!(serial.get("trimmed").is_none(), "{serial}");
    }
}

fn relay() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/devkitc-wifi-mqtt-relay")
}

/// The lines a frame's `network` carries, as text.
fn network_lines(frame: &Value) -> Vec<String> {
    (frame["network"]["lines"].as_array().into_iter().flatten())
        .map(|line| line["text"].as_str().unwrap().to_string())
        .collect()
}

/// The frames carry each network line once, in order, as `step` lists it, and a viewer that
/// joins later sees the lines the session already has.
#[test]
fn network_lines_reach_each_frame_once_and_a_joiner_sees_them_all() {
    let root = relay();
    let mut live = Live::new("t", Files::disk());
    let opened = live.run(&parse_at("open", &root));
    assert!(opened.ok(), "{}", opened.text());
    let mut feed = Feed::default();
    let joined = feed.join(&live);
    assert!(
        joined
            .iter()
            .all(|message| message.get("network").is_none()),
        "nothing happened on the network yet: {joined:?}"
    );

    let mut seen: Vec<String> = Vec::new();
    let take = |frames: Vec<Value>, seen: &mut Vec<String>| {
        for frame in frames {
            if let Some(network) = frame.get("network") {
                assert_eq!(
                    network["from"].as_u64().unwrap() as usize,
                    seen.len(),
                    "{network}"
                );
                assert!(network.get("replace").is_none(), "{network}");
                seen.extend(network_lines(&frame));
            }
        }
    };
    let stepped = live.run(&parse_at(
        "step --until network.mqtt state/relay off --timeout 10s",
        &root,
    ));
    assert!(stepped.ok(), "{}", stepped.text());
    take(feed.after(&live, &stepped), &mut seen);
    assert!(
        seen.iter()
            .any(|line| line == "mqtt board connected as devkitc-relay"),
        "{seen:?}"
    );
    let published = live.run(&parse_at("set network.mqtt.publish cmd/relay on", &root));
    assert!(published.ok(), "{}", published.text());
    take(feed.after(&live, &published), &mut seen);
    let stepped = live.run(&parse_at(
        "step --until network.mqtt state/relay on --timeout 1s",
        &root,
    ));
    assert!(stepped.ok(), "{}", stepped.text());
    take(feed.after(&live, &stepped), &mut seen);
    for line in [
        "mqtt broker pub cmd/relay on",
        "mqtt board pub state/relay on",
    ] {
        assert!(seen.iter().any(|seen| seen == line), "{line}: {seen:?}");
    }
    assert!(
        feed.now(&live, None).is_empty(),
        "a line already sent is not sent again"
    );

    let frame = Feed::default()
        .join(&live)
        .into_iter()
        .find(|message| message["type"] == "frame")
        .expect("a joiner gets a frame");
    assert_eq!(frame["network"]["from"], 0);
    assert_eq!(frame["network"]["replace"], true);
    assert_eq!(network_lines(&frame), seen);
}

fn oled() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-oled")
}

/// A screen whose frame memory has not moved since the last sample shares that sample's pixels,
/// so a tick with no new frame draws, copies and compares no pixels, and its frame carries no
/// glass. The OLED's sketch draws once, by 266 ms, and then writes nothing.
#[test]
fn a_screen_with_no_new_frame_draws_no_pixels() {
    let root = oled();
    let mut live = Live::new("t", Files::disk());
    assert!(live.run(&parse_at("open", &root)).ok());
    let mut feed = Feed::default();
    feed.join(&live);
    let blank = live.sample().unwrap();
    assert!(live.run(&parse_at("step 300ms", &root)).ok());
    let drawn = live.sample().unwrap();
    let frame = feed
        .frame(drawn.clone(), &[], &NetworkLines::default(), None)
        .unwrap();
    assert_eq!(frame["screens"][0]["lit"], true, "{frame}");
    assert_eq!(frame["screen_light"], json!([1.0]));
    assert!(!std::sync::Arc::ptr_eq(
        &blank.screens[0].rgba,
        &drawn.screens[0].rgba
    ));
    assert!(live.run(&parse_at("step 100ms", &root)).ok());
    let still = live.sample().unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &drawn.screens[0].rgba,
        &still.screens[0].rgba
    ));
    assert_eq!(drawn.screens, still.screens);
    let frame = feed
        .frame(still, &[], &NetworkLines::default(), None)
        .unwrap();
    assert!(frame.get("screens").is_none(), "{frame}");
}

/// LiquidCrystal's HelloWorld writes the seconds in every loop, so the panel moves all the time
/// and its glass once a second. A frame carries the glass only then.
#[test]
fn a_screen_written_the_same_text_again_sends_no_glass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-lcd1602");
    let mut live = Live::new("t", Files::disk());
    assert!(live.run(&parse_at("open", &root)).ok());
    assert!(live.run(&parse_at("step 400ms", &root)).ok());
    let mut feed = Feed::default();
    feed.join(&live);
    let mut glasses = 0;
    for _ in 0..100 {
        assert!(live.run(&parse_at("step 16ms", &root)).ok());
        let sample = live.sample().unwrap();
        let frame = feed.frame(sample, &[], &NetworkLines::default(), None);
        glasses += usize::from(frame.unwrap().get("screens").is_some());
    }
    assert_eq!(glasses, 1);
}

/// A servo's shaft angle reaches the viewer in each frame's `horn_deg`. The sweep's shaft is near
/// 0° at 200 ms and turns on from there.
#[test]
fn a_frame_carries_the_servo_s_horn_angle() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-servo-sweep");
    let mut live = Live::new("t", Files::disk());
    assert!(live.run(&parse_at("open", &root)).ok());
    assert_eq!(
        live.scene().unwrap()["channels"]["horns"],
        json!(["@servo"])
    );
    let mut feed = Feed::default();
    feed.join(&live);
    let mut horn = |live: &mut Live, line: &str| {
        assert!(live.run(&parse_at(line, &root)).ok());
        let frame = feed
            .frame(live.sample().unwrap(), &[], &NetworkLines::default(), None)
            .unwrap();
        frame["horn_deg"][0]
            .as_f64()
            .unwrap_or_else(|| panic!("{frame}"))
    };
    let low = horn(&mut live, "step 200ms");
    let high = horn(&mut live, "step 1500ms");
    assert!(high - low > 20.0, "{low}° then {high}°");
}
