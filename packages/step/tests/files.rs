//! Reads whole STEP files. Those in `data/` are simple shapes made for these tests, and
//! their volumes and areas come from the kernel that made them, or from the formula.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::path::PathBuf;

use orbe_step::math::V3;
use orbe_step::{Error, Model, Options, glb, read};

fn data(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/{name}.step"));
    std::fs::read(path).unwrap()
}

fn open(name: &str) -> Model {
    let m = read(&data(name), &Options::default()).unwrap();
    assert_eq!(m.warnings, Vec::<String>::new(), "{name}");
    m
}

#[track_caller]
fn near(what: &str, got: f64, want: f64, part: f64) {
    assert!(
        (got - want).abs() <= part * want.abs().max(1e-9),
        "{what}: {got} is not {want}"
    );
}

/// Name, volume, area.
const SHAPES: &[(&str, f64, f64)] = &[
    ("box", 1000.0, 700.0),
    ("box_inch", 1000.0, 700.0),
    ("box_hole", 3200.0 - 128.0 * PI, 1440.0 + 32.0 * PI),
    ("cone", 200.0 * PI / 3.0, 226.728),
    ("ellipse_prism", 126.0 * PI, 328.667),
    ("hollow", 3200.0 - 36.0 * PI, 1440.0 + 36.0 * PI),
    ("loft", 639.299, 426.905),
    ("mirrored", 3072.430, 1521.179),
    ("nurbs_cone", 200.0 * PI / 3.0, 226.728),
    ("nurbs_sphere", 288.0 * PI, 144.0 * PI),
    ("open_tray", 932.0, 1896.0),
    ("sphere", 288.0 * PI, 144.0 * PI),
    ("sphere_part", 460.427, 348.184),
    ("sphere_side_hole", 2082.025, 864.933),
    ("torus", 64.0 * PI * PI, 64.0 * PI * PI),
    ("torus_hole", 1380.180, 985.693),
    ("torus_inner", 316.353, 229.952),
    ("torus_part", 201.062, 226.195),
    ("vase_revolve_part", 215.692, 248.594),
];

#[test]
fn shapes_have_their_size_and_are_closed() {
    for (name, volume, area) in SHAPES {
        let m = open(name).measure();
        if *name != "open_tray" {
            near(name, m.volume, *volume, 0.01);
            near(name, m.area, *area, 0.01);
        }
        assert_eq!(m.open_edges, 0, "{name}");
        assert_eq!(m.solids, 1, "{name}");
    }
}

#[test]
fn an_inch_file_reads_in_millimetres() {
    let (a, b) = (open("box").measure(), open("box_inch").measure());
    assert!(a.bounds.min.dist(b.bounds.min) < 1e-6);
    assert!(
        b.bounds.max.dist(V3 {
            x: 20.0,
            y: 10.0,
            z: 5.0
        }) < 1e-6
    );
}

#[test]
fn finer_triangles_come_closer() {
    let size = |angle| {
        let options = Options {
            angle,
            chord: Some(1.0),
            ..Options::default()
        };
        let m = read(&data("torus_hole"), &options).unwrap().measure();
        ((m.volume - 1380.180).abs(), m.triangles)
    };
    let (coarse, fine) = (size(0.5), size(0.1));
    assert!(fine.0 < coarse.0 / 5.0 && fine.1 > coarse.1 * 4);
}

#[test]
fn an_assembly_keeps_names_places_and_colours() {
    let m = open("assembly");
    assert_eq!(m.roots.len(), 1);
    let root = &m.nodes[m.roots[0]];
    assert_eq!(root.name, "assembly");
    let names: Vec<&str> = root
        .children
        .iter()
        .map(|c| m.nodes[*c].name.as_str())
        .collect();
    assert_eq!(
        names,
        ["plate", "post \u{e9}", "post \u{e9}", "post \u{e9}", "ball"]
    );
    // Three posts are one shape in three places.
    assert_eq!(m.shapes.len(), 3);
    let posts: BTreeSet<_> = root.children[1..4]
        .iter()
        .map(|c| m.nodes[*c].shape)
        .collect();
    assert_eq!(posts.len(), 1);
    let colours: BTreeSet<[i64; 3]> = m
        .shapes
        .iter()
        .flat_map(|s| &s.bodies)
        .flat_map(|b| &b.faces)
        .filter_map(|f| f.colour)
        .map(|c| [0, 1, 2].map(|i| (c[i] * 100.0).round() as i64))
        .collect();
    let want = [[10, 60, 20], [80, 80, 80], [90, 10, 10], [100, 100, 0]];
    assert_eq!(colours, BTreeSet::from(want));
    let size = m.measure();
    near("volume", size.volume, 2541.475, 0.01);
    near("area", size.area, 1805.841, 0.01);
    near(
        "inch volume",
        open("assembly_inch").measure().volume,
        2005.310,
        0.01,
    );
}

#[test]
fn the_same_file_gives_the_same_bytes() {
    for name in ["assembly", "nurbs_sphere", "torus_hole"] {
        assert_eq!(glb::write(&open(name)), glb::write(&open(name)), "{name}");
    }
}

#[test]
fn the_glb_holds_its_parts() {
    let b = glb::write(&open("assembly"));
    let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!((&b[..4], word(4), word(8)), (&b"glTF"[..], 2, b.len()));
    let end = 20 + word(12);
    let json = std::str::from_utf8(&b[20..end]).unwrap();
    assert!(json.contains("\"name\":\"post \u{e9}\"") && json.contains("\"materials\""));
    assert_eq!(json.matches("\"primitives\"").count(), 3);
    assert_eq!(
        (word(end), &b[end + 4..end + 8]),
        (b.len() - end - 8, &b"BIN\0"[..])
    );
}

fn file(data: &str) -> Vec<u8> {
    format!("ISO-10303-21;HEADER;ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;").into_bytes()
}

fn fails(bytes: &[u8], options: &Options) -> Error {
    read(bytes, options).unwrap_err()
}

#[test]
fn a_file_without_a_shape_says_so() {
    let o = Options::default();
    let e = fails(&file("#1=CARTESIAN_POINT('',(0.,0.,0.));"), &o);
    assert_eq!(e.to_string(), "the STEP file holds no solid or surface");
    let e = fails(b"solid ascii stl", &o);
    assert_eq!(e.to_string(), "this is not a STEP file");
    let sphere = data("sphere");
    let e = fails(&sphere[..sphere.len() / 2], &o);
    assert!(
        e.to_string()
            .starts_with("the STEP file is broken at line "),
        "{e}"
    );
}

#[test]
fn limits_end_a_file_that_is_too_big() {
    let few = |o: Options| fails(&data("assembly"), &o);
    let max_bytes = 1000;
    let max_triangles = 50;
    let max_nodes = 3;
    let d = Options::default;
    for e in [
        few(Options { max_bytes, ..d() }),
        few(Options {
            max_triangles,
            ..d()
        }),
        few(Options { max_nodes, ..d() }),
    ] {
        assert!(matches!(e, Error::TooBig(_)), "{e}");
    }
}

#[test]
fn numbers_beyond_reach_leave_faces_out() {
    let text = String::from_utf8(data("sphere")).unwrap();
    let bad = text.replace(
        "SPHERICAL_SURFACE('',#23,6.)",
        "SPHERICAL_SURFACE('',#23,1.E200)",
    );
    assert_ne!(text, bad);
    let m = read(bad.as_bytes(), &Options::default()).unwrap();
    assert_eq!(m.warnings.len(), 1);
    assert_eq!(m.measure().triangles, 0);
}

/// `n` parts, each holding the next one twice.
fn nested(n: usize, last: usize) -> Vec<u8> {
    let mut s = String::new();
    for i in 1..=n {
        s += &format!("#{i}=PRODUCT_DEFINITION('p{i}','',$,$);");
        let next = if i == n { last } else { i + 1 };
        for k in 1..=2 {
            s += &format!(
                "#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{i},#{next},$);",
                i + 1000 * k
            );
        }
    }
    file(&s)
}

#[test]
fn parts_inside_parts_without_end_are_refused() {
    let o = Options::default();
    assert!(matches!(fails(&nested(60, 999), &o), Error::TooBig(_)));
    assert!(matches!(fails(&nested(5, 1), &o), Error::Loop(_)));
    assert!(matches!(fails(&nested(5, 2), &o), Error::Loop(_)));
}

/// Damages a file in one of a few ways, the same way for the same seed.
fn damage(text: &[u8], seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) as usize % n.max(1)
    };
    let mut out = text.to_vec();
    for _ in 0..=next(4) {
        let at = next(out.len());
        match next(5) {
            0 => out[at] = b"0123456789.,()#'$*=;-E T"[next(24)],
            1 => {
                // Another number in place of one.
                let digit = |b: &u8| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'E');
                let from = out[at..].iter().position(digit).map_or(at, |i| at + i);
                let to = out[from..]
                    .iter()
                    .position(|b| !digit(b))
                    .map_or(from, |i| from + i);
                let new: &[u8] = [
                    &b"0."[..],
                    b"-1.",
                    b"1.E300",
                    b"1.E-300",
                    b"1.E9",
                    b"3",
                    b"99999999",
                    b"0.5",
                ][next(8)];
                out.splice(from..to, new.iter().copied());
            }
            2 => {
                // Another record where one was meant.
                if let Some(i) = out[at..].iter().position(|b| *b == b'#') {
                    let n = next(400).to_string().into_bytes();
                    let from = at + i + 1;
                    let to = out[from..]
                        .iter()
                        .position(|b| !b.is_ascii_digit())
                        .map_or(from, |i| from + i);
                    out.splice(from..to, n);
                }
            }
            3 => {
                // One record less.
                let end = |from: usize| out[from..].iter().position(|b| *b == b';');
                if let Some(a) = end(at)
                    && let Some(b) = end(at + a + 1)
                {
                    out.drain(at + a + 1..=at + a + 1 + b);
                }
            }
            _ => {
                if next(4) == 0 {
                    out.truncate(at);
                }
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// Every damaged file ends in a model or a message. `STEP_DAMAGE` sets how many are tried of
/// each shape, and `STEP_FILES` names a folder of other files to damage. The files are shared
/// out over four tests, which run side by side.
#[test]
fn damaged_files_end_cleanly_1() {
    damaged_files_end_cleanly(0);
}

#[test]
fn damaged_files_end_cleanly_2() {
    damaged_files_end_cleanly(1);
}

#[test]
fn damaged_files_end_cleanly_3() {
    damaged_files_end_cleanly(2);
}

#[test]
fn damaged_files_end_cleanly_4() {
    damaged_files_end_cleanly(3);
}

fn damaged_files_end_cleanly(part: usize) {
    let number = |k: &str| std::env::var(k).ok().and_then(|n| n.parse::<u64>().ok());
    let tries = number("STEP_DAMAGE").unwrap_or(25);
    let from = number("STEP_SEED").unwrap_or(0);
    let options = Options {
        max_triangles: 200_000,
        max_nodes: 2000,
        ..Options::default()
    };
    let mut files: Vec<(String, Vec<u8>)> = SHAPES
        .iter()
        .map(|s| s.0)
        .chain(["assembly"])
        .map(|n| (n.to_string(), data(n)))
        .collect();
    if let Ok(dir) = std::env::var("STEP_FILES") {
        files = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().path())
            .map(|p| (p.display().to_string(), std::fs::read(p).unwrap()))
            .collect();
        files.sort();
    }
    let mut slowest = (0.0, String::new());
    let mut crashed: Vec<String> = Vec::new();
    for (name, text) in files.iter().skip(part).step_by(4) {
        for seed in from..from + tries {
            let bad = damage(text, seed);
            let start = std::time::Instant::now();
            let done = std::panic::catch_unwind(|| {
                if let Ok(m) = read(&bad, &options) {
                    let size = glb::write(&m).len();
                    assert!(size > 0 && m.measure().area.is_finite());
                }
            });
            if done.is_err() {
                crashed.push(format!("{name} with seed {seed}"));
            }
            let took = start.elapsed().as_secs_f64();
            assert!(took < 20.0, "{name} with seed {seed} took {took} s");
            if took > slowest.0 {
                slowest = (took, format!("{name} with seed {seed}"));
            }
        }
    }
    assert_eq!(crashed, Vec::<String>::new());
    println!("slowest: {} in {:.2} s", slowest.1, slowest.0);
}
