//! The layout at a time. A fresh session runs the scene that long, and each joint follows what
//! the session reads then.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orbe_session::{Command, Data, Duration, Files, Live, Reading, layout_at};

fn sweep() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks/nano-servo-sweep")
}

/// The horn angle the Block's test reads after each of its steps, in one session.
fn read_angles(steps: &[u64]) -> Vec<f64> {
    let mut live = Live::new("read", Files::disk());
    let mut angles = Vec::new();
    let mut run = |line: &str| {
        let command = Command::parse(line, &sweep()).unwrap().unwrap();
        let reply = live.run(&command);
        assert!(reply.ok(), "{line}: {}", reply.text());
        reply
    };
    run("open");
    for ms in steps {
        run(&format!("step {ms}ms"));
        let Data::Got(got) = run("get @servo.angle").data else {
            panic!("get gives a reading");
        };
        let Reading::Quantity { value, .. } = got.value else {
            panic!("a servo's angle is a quantity, got {:?}", got.value);
        };
        angles.push(value);
    }
    angles
}

#[test]
fn the_horn_turns_to_the_angle_the_test_reads_at_that_time() {
    // Three of the five moments the Block's test reads, with its bounds at each: on the way up,
    // near the top, and near 0° after the horn has turned back. Each runs the scene again from
    // the start, so the other two are left to the Block's own test.
    let steps = [1000, 1700, 2800];
    let bounds = [(60.0, 75.0), (170.0, 180.0), (0.0, 15.0)];
    let read = read_angles(&steps);
    let mut at = 0;
    for ((ms, (low, high)), read) in steps.iter().zip(bounds).zip(read) {
        at += ms;
        let layout = layout_at(
            Files::disk(),
            &sweep().join("scene.jsonc"),
            Duration::from_ms(at),
            BTreeMap::new(),
        )
        .unwrap_or_else(|e| panic!("the layout at {at} ms: {e:?}"));
        let horn = layout.parts["servo"].joints["horn"].value;
        assert_eq!(horn, Some(read), "at {at} ms");
        assert!(
            low < read && read < high,
            "at {at} ms the horn is at {read}"
        );
    }
}

#[test]
fn a_joint_given_by_hand_keeps_its_value() {
    let joints = BTreeMap::from([("servo.horn".to_string(), 30.0)]);
    let layout = layout_at(
        Files::disk(),
        &sweep().join("scene.jsonc"),
        Duration::from_ms(1000),
        joints,
    )
    .unwrap();
    assert_eq!(layout.parts["servo"].joints["horn"].value, Some(30.0));
}
