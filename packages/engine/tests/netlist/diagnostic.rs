use orbe_model::Time;

use orbe_engine::blob::{Role, Sha256, Source};
use orbe_engine::diagnostic::{
    AnalysisRule, BlobRule, BodyDiodeExcursion, CurrentLimitExcursion, Diagnostic, Excursion,
    Feature, FirmwareRule, InputLevel, LinkKind, LinkLevel, LinkLevels, LinkLimit, LowSupplyWork,
    ProtocolRule, ReversedExcursion, ScheduleRule, Severity, SlowEdge, Solve, SupplyExcursion,
    TemperatureExcursion, UndrivenNet, UndrivenRule, ValueRule, VoltageExcursion, VoltageLimit,
    WaveformRule, WorldRule,
};
use orbe_engine::name::{Name, NameError, Ref};
use orbe_engine::netlist::{Average, Basis};
use orbe_mcu::{Crash, FlashRefusal, ResetReason, Setting, Unsupported};

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

fn part(text: &str) -> Ref {
    Ref::Part(name(text))
}

fn samples() -> Vec<Diagnostic> {
    vec![
        Diagnostic::NetlistSyntax {
            path: "parts[0]".into(),
            line: 7,
            column: 21,
            detail: "unknown field `resistence`".into(),
        },
        Diagnostic::NetlistVersion {
            found: 2,
            supported: &[1],
        },
        Diagnostic::NetlistName {
            path: "parts[0].name".into(),
            name: "net".into(),
            problem: NameError::Reserved,
        },
        Diagnostic::NetlistDuplicate { name: part("r1") },
        Diagnostic::NetlistUnknownNet {
            pin: Ref::Pin(name("r2"), name("b")),
            net: "gnd2".into(),
        },
        Diagnostic::NetlistPins {
            part: part("r1"),
            missing: vec!["b"],
            unexpected: vec!["c".into()],
        },
        Diagnostic::NetlistUnit {
            part: part("r1"),
            field: "resistance".into(),
            expected: "ohm",
            found: "kohm".into(),
        },
        Diagnostic::NetlistValue {
            part: part("r1"),
            field: "resistance".into(),
            value: 0.0,
            rule: ValueRule::Positive,
        },
        Diagnostic::NetlistGround {
            net: "earth".into(),
        },
        Diagnostic::NetFloating {
            net: Ref::Net(name("isle")),
        },
        Diagnostic::NoSupply {
            part: part("u1"),
            pins: vec!["VCC", "AVCC"],
        },
        Diagnostic::SolverSingular {
            at: Time::ZERO,
            unknown: part("v2"),
        },
        Diagnostic::SolverNonFinite {
            at: Time::ZERO,
            unknown: part("r1"),
        },
        Diagnostic::SolverTooLarge {
            at: Time::ZERO,
            unknowns: 4097,
            limit: 4096,
        },
        Diagnostic::SolverStepLimit {
            at: Time::ZERO,
            limit: 100_000_000,
        },
        Diagnostic::SolverStepWork {
            at: Time::ZERO,
            limit: 1 << 30,
        },
        Diagnostic::SolverConvergence {
            at: Time::ZERO,
            unknown: part("led1"),
            iterations: 1310,
            gmin: None,
            source_scale: 0.75,
            solve: Solve::Ladder,
        },
        Diagnostic::RatingCurrent(Box::new(Excursion {
            quantity: "#led1.i".parse().unwrap(),
            limit: 0.03,
            peak: 0.5,
            peak_at: Time::ZERO,
            first: Time::ZERO,
            over_ps: None,
            basis: Basis::Peak,
            sample: 0.5,
            held_ps: None,
            characterized: false,
            limited: false,
        })),
        Diagnostic::RatingPower(Box::new(Excursion {
            quantity: "#r1.p".parse().unwrap(),
            limit: 0.25,
            peak: 3.0,
            peak_at: Time::from_ps(7),
            first: Time::from_ps(5),
            over_ps: Some(4),
            basis: Basis::Sustained {
                tau_ps: 10_200_000_000,
                average: Average::Mean,
            },
            sample: 3.25,
            held_ps: None,
            characterized: false,
            limited: false,
        })),
        Diagnostic::NetlistSchedule {
            part: part("sw1"),
            field: "events",
            event: 1,
            rule: ScheduleRule::TooClose,
            end_ps: 0,
        },
        Diagnostic::NetlistAnalysis {
            field: "max_step_ps",
            value: 999,
            rule: AnalysisRule::StepUnder1ns,
        },
        Diagnostic::TraceTooLarge {
            rows: 5,
            limit: 4,
            columns: 2,
            at: None,
        },
        Diagnostic::ChipUnsettled {
            at: Time::from_ps(3_000),
            chips: vec![part("u1"), part("u2")],
            rounds: 8,
            weak_supply: None,
        },
        Diagnostic::NetlistWaveform {
            part: part("i1"),
            field: "current.width_ps".into(),
            value: 1500,
            rule: WaveformRule::TooClose,
        },
        Diagnostic::ChipProtocol {
            part: part("lcd1"),
            at: Time::from_ps(4_000),
            rule: ProtocolRule::Command,
        },
        Diagnostic::ChipUnmodeledFeature {
            part: part("lcd1"),
            at: Time::from_ps(4_100),
            feature: Feature::PixelFormat,
        },
        Diagnostic::ChipSupplyLow {
            part: part("srv1"),
            at: Time::from_ps(4_200),
            work: LowSupplyWork::Move,
        },
        Diagnostic::ChipInputLevel(Box::new(InputLevel {
            pin: Ref::Pin(name("m1"), name("DIN")),
            at: Time::from_ps(4_500),
            volts: 3.3,
            low: 0.8,
            high: 3.5,
            fall: 1.65,
            rise: 2.65,
        })),
        Diagnostic::NetSlowEdge(Box::new(SlowEdge {
            net: Ref::Net(name("sda")),
            at: Time::from_ps(5_000),
            seconds: 380e-9,
            limit: 300e-9,
            rule: orbe_engine::edges::EdgeRule::I2c(orbe_engine::edges::I2cMode::Fast),
            ohms: 4700.0,
            farads: 67e-12,
            wiring: 47e-12,
        })),
        Diagnostic::NetUndriven(Box::new(UndrivenNet {
            rule: UndrivenRule::Gate,
            pin: Ref::Pin(name("q1"), name("gate")),
            net: Ref::Net(name("g1")),
            at: Time::from_ps(5_500),
            over_ps: 66_000_000_000,
            volts: 2.38,
            amps: Some(0.7),
            clock: None,
        })),
        Diagnostic::CapacitorPowerOnSurge {
            part: part("c1"),
            farads: 1e-3,
            volts: 4.77,
        },
        Diagnostic::ChipLinkMiswired {
            part: part("lcd1"),
            at: Time::from_ps(6_000),
            sender: name("rp1"),
        },
        Diagnostic::ChipLinkUnsupported {
            pin: Ref::Pin(name("u1"), name("GPIO4")),
            other: Ref::Pin(name("r1"), name("a")),
            at: Time::from_ps(7_000),
            peripheral: "RMT",
            kind: LinkKind::Pulses,
        },
        Diagnostic::ChipLinkLevels(Box::new(LinkLevels {
            pin: Ref::Pin(name("u1"), name("GPIO38")),
            other: Ref::Pin(name("led"), name("DIN")),
            net: Ref::Net(name("led_din")),
            at: Time::from_ps(7_500),
            peripheral: "RMT",
            kind: LinkKind::Pulses,
            level: LinkLevel::High,
            volts: 1.245_283,
            limit: LinkLimit::Vih,
            limit_volts: 2.31,
        })),
        Diagnostic::RatingSupplyLow(SupplyExcursion {
            pin: Ref::Pin(name("u1"), name("VDD")),
            min: 1.71,
            clock_hz: None,
            voltage: 1.542,
            peak_at: Time::from_ps(9_500),
            first: Time::from_ps(8_500),
            over_ps: Some(2_000),
        }),
        Diagnostic::RatingSupplyReversed(ReversedExcursion {
            pin: Ref::Pin(name("u1"), name("VCC")),
            floor: -0.3,
            voltage: -4.76,
            peak_at: Time::from_ps(8_900),
            first: Time::from_ps(8_700),
            over_ps: Some(2_000),
            rated: true,
            blocked: false,
        }),
        Diagnostic::RegulatorCurrentLimit(CurrentLimitExcursion {
            pin: Ref::Pin(name("u1"), name("out")),
            limit: 0.03,
            target: 3.3,
            voltage: 3.003,
            current: 0.030007,
            peak_at: Time::from_ps(9_000),
            first: Time::from_ps(8_000),
            over_ps: Some(2_000),
        }),
        Diagnostic::MosfetBodyDiode(BodyDiodeExcursion {
            part: part("m1"),
            channel: "nmos",
            forward_voltage: 0.8,
            peak: 3.304,
            peak_at: Time::from_ps(10_500),
            first: Time::from_ps(9_500),
            over_ps: Some(2_000_000),
        }),
        Diagnostic::NetworkHttp {
            at: Time::from_ps(11_000),
            method: "GET".into(),
            host: "plain.orbe.test".into(),
            path: "/missing".into(),
            status: 404,
        },
        Diagnostic::NetworkTls {
            at: Time::from_ps(12_000),
            host: "api.orbe.test".into(),
        },
        Diagnostic::NetworkDns {
            at: Time::from_ps(13_000),
            part: Some("#board".parse().unwrap()),
            name: "example.com".into(),
        },
        Diagnostic::NetworkJoin {
            at: Time::from_ps(14_000),
            part: None,
        },
        Diagnostic::NetworkUnreachable {
            at: Time::from_ps(15_000),
            part: Some("#board".parse().unwrap()),
            ip: "8.8.8.8".into(),
        },
    ]
}

/// A sample of each code `samples` leaves out, so every code has one for the generated page.
fn other_samples() -> Vec<Diagnostic> {
    let at = Time::from_ps(5_000);
    let u1 = || part("u1");
    let pc = 0x4200_0010;
    vec![
        Diagnostic::NetlistFirmware {
            part: u1(),
            line: Some(3),
            rule: FirmwareRule::Checksum,
        },
        Diagnostic::NetlistBlob {
            part: u1(),
            role: Role::Elf,
            sha256: Sha256::of(b"elf"),
            rule: BlobRule::Missing,
            bytes: 3,
            found: None,
            source: Source::Folders,
        },
        Diagnostic::NetlistSameNet {
            pin: Ref::Pin(name("u1"), name("GND_22")),
            with: Ref::Pin(name("u1"), name("GND_8")),
            found: name("agnd"),
            expected: name("gnd"),
        },
        Diagnostic::NetlistWorld {
            part: Some(part("t1")),
            field: "resistance.quantity".into(),
            name: "wind".into(),
            rule: WorldRule::Unknown,
        },
        Diagnostic::NetShort {
            part: part("v1"),
            net: Ref::Net(name("n1")),
        },
        Diagnostic::ChipSupplyCycling {
            part: u1(),
            net: Ref::Net(name("vcc")),
            at,
            period_ps: 1_000,
        },
        Diagnostic::ChipFloatingInput {
            pin: Ref::Pin(name("u1"), name("PD2")),
            net: Ref::Net(name("d2")),
            at,
        },
        Diagnostic::ChipUnsupportedInstruction {
            part: u1(),
            at,
            op: "unknown",
            reason: Unsupported::Op,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipUnmappedFetch {
            part: u1(),
            at,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipHalted {
            part: u1(),
            at,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipUnsupportedSetting {
            part: u1(),
            at,
            peripheral: "SPI2",
            setting: Setting::Transfer("dma"),
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipWatchdog {
            part: u1(),
            at,
            watchdog: "TIMG0",
            stage: 0,
            reset: "system",
        },
        Diagnostic::ChipEfuseProgram {
            part: u1(),
            at,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipFlashCommand {
            part: u1(),
            at,
            command: Some(0x01),
            reason: FlashRefusal::StatusWrite,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipUnsupportedClock {
            part: u1(),
            at,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipRestart {
            part: u1(),
            at,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipCrashed {
            part: u1(),
            at,
            kind: Crash::StackCanary,
            pc: Some(pc),
            app: true,
            symbol: None,
            times: 1,
        },
        Diagnostic::ChipStackOverflow {
            part: u1(),
            at,
            sp: 0xfa,
            pc: 0x2ec,
            symbol: None,
        },
        Diagnostic::ChipFaultRestart {
            part: u1(),
            at,
            reason: ResetReason::Panic,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipStrap {
            part: u1(),
            at,
            pin: "GPIO12",
            high: true,
        },
        Diagnostic::ChipFlashPin {
            part: u1(),
            at,
            pin: "GPIO6",
            pc,
            app: true,
            symbol: None,
        },
        Diagnostic::ChipPowerOnRestart { part: u1(), at },
        Diagnostic::ChipUnmappedLoad {
            part: u1(),
            at,
            address: 0x6000_0000,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipPsramPastEnd {
            part: u1(),
            at,
            address: 0x3d80_0000,
            write: true,
            pc,
            app: false,
            symbol: None,
        },
        Diagnostic::ChipUnmodeledRegister {
            part: u1(),
            at,
            address: 0x6000_8088,
            register: "RTCIO+0x88".into(),
            pc,
            app: false,
            symbol: None,
            write: true,
            kept: false,
        },
        Diagnostic::TraceRowInterpolated {
            at,
            from: Time::from_ps(4_000),
            to: Time::from_ps(6_000),
        },
        Diagnostic::RatingVoltage(Box::new(VoltageExcursion {
            over: None,
            pin: Ref::Pin(name("u1"), name("PC0")),
            low: Some(-0.5),
            high: Some(5.5),
            peak: 9.0,
            peak_at: Time::ZERO,
            first: Time::ZERO,
            over_ps: None,
            limit: VoltageLimit::Rated,
        })),
        Diagnostic::RatingTemperature(TemperatureExcursion {
            part: u1(),
            low: -40.0,
            high: 85.0,
            peak: 90.0,
            peak_at: at,
            first: at,
            over_ps: Some(1_000),
        }),
    ]
}

fn by_code<'a>(found: &'a [Diagnostic], code: &str) -> &'a Diagnostic {
    found
        .iter()
        .find(|diagnostic| diagnostic.code() == code)
        .unwrap_or_else(|| panic!("missing {code}"))
}

fn is_code(code: &str) -> bool {
    let mut parts = code.split('.');
    let Some(head) = parts.next() else {
        return false;
    };
    if head.is_empty() || !head.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut tails = 0;
    for part in parts {
        tails += 1;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return false;
        }
    }
    tails >= 1
}

/// Every engine code has a group, and the table names no engine code twice. The scene's lint
/// codes follow the engine's.
#[test]
fn every_code_has_one_group() {
    let found: Vec<Diagnostic> = samples().into_iter().chain(other_samples()).collect();
    for diagnostic in &found {
        let rows = orbe_engine::diagnostic::GROUPS
            .iter()
            .filter(|(code, _)| *code == diagnostic.code())
            .count();
        assert_eq!(rows, 1, "{} needs one row in GROUPS", diagnostic.code());
    }
    let mut seen = std::collections::BTreeSet::new();
    for (code, _) in orbe_engine::diagnostic::GROUPS {
        assert!(seen.insert(code), "{code} has two rows in GROUPS");
    }
}

/// Each warning an `accept` may name has a subject, and every sample of it carries a ref of a
/// kind its code can be about, so an entry that names one covers it. A network warning may name
/// no station. Every rating of every catalog part is checked the same way, by the name its
/// warning prints, in the session crate.
#[test]
fn every_acceptable_code_names_its_subject() {
    use orbe_engine::diagnostic::{GROUPS, Group, Subject};
    for (code, group) in GROUPS {
        let acceptable =
            matches!(group, Group::BuildProblem | Group::Margin) && *code != "net.short";
        assert_eq!(!Subject::of(code).is_empty(), acceptable, "{code}");
    }
    let found: Vec<Diagnostic> = samples().into_iter().chain(other_samples()).collect();
    for diagnostic in &found {
        if Subject::of(diagnostic.code()).is_empty() || diagnostic.code().starts_with("network.") {
            continue;
        }
        assert!(
            !diagnostic.subjects().is_empty(),
            "{} carries no ref of its subject: {:?}",
            diagnostic.code(),
            diagnostic.refs()
        );
    }
}

#[test]
fn codes_are_unique_and_match_the_grammar() {
    let found = samples();
    let mut seen = std::collections::BTreeSet::new();
    for diagnostic in &found {
        let code = diagnostic.code();
        assert!(is_code(code), "{code}");
        assert!(seen.insert(code), "duplicate code {code}");
    }
}

/// The line in `docs/engine/diagnostics.md` above which the page is written by hand. Below it,
/// each code's section is generated from its `Diagnostic` variant.
const GENERATED: &str = "<!-- Each code below is generated from its `Diagnostic` variant in packages/engine/src/diagnostic.rs. Run scripts/bless.sh after changing one. -->";

/// Each variant of `Diagnostic` in `src/diagnostic.rs` with the text of its doc comment, in the
/// order the enum declares them.
fn variant_docs() -> Vec<(String, Vec<String>)> {
    let source =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/diagnostic.rs")).unwrap();
    let body = source
        .split_once("pub enum Diagnostic {\n")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    let mut variants = Vec::new();
    let mut doc = Vec::new();
    for line in body.lines() {
        if let Some(text) = line.strip_prefix("    ///") {
            doc.push(text.strip_prefix(' ').unwrap_or(text).to_owned());
        } else if line.starts_with("    ") && line[4..].starts_with(char::is_uppercase) {
            let name: String = line[4..]
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            assert!(!doc.is_empty(), "Diagnostic::{name} has no doc comment");
            variants.push((name, std::mem::take(&mut doc)));
        }
    }
    variants
}

/// Doc comment lines as Markdown, with each paragraph and list item on one line. Code blocks,
/// table rows and headings stay as they are.
fn markdown(doc: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut fence = false;
    let mut joinable = false;
    for line in doc {
        if line.starts_with("```") {
            fence = !fence;
            out.push(line.clone());
            joinable = false;
        } else if fence {
            out.push(line.clone());
        } else if line.is_empty() {
            out.push(String::new());
            joinable = false;
        } else if line.starts_with('|') || line.starts_with('#') {
            out.push(line.clone());
            joinable = false;
        } else if joinable && (line.starts_with(' ') || !is_item(line)) {
            let last = out.last_mut().unwrap();
            last.push(' ');
            last.push_str(line.trim_start());
        } else {
            out.push(line.clone());
            joinable = true;
        }
    }
    out.join("\n")
}

/// Whether `line` starts a list item, `- ` or a number and `. `.
fn is_item(line: &str) -> bool {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    line.starts_with("- ") || (digits > 0 && line[digits..].starts_with(". "))
}

/// `a`, `a and b`, or `a, b and c`, each in backticks.
fn listed(keys: &[&String]) -> String {
    let keys: Vec<String> = keys.iter().map(|key| format!("`{key}`")).collect();
    match keys.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The page is its hand-written opening, then one section per code, generated from the code's
/// variant and its sample. A section gives the code's severity and the `data` keys its sample
/// writes, then the variant's doc comment.
fn diagnostics_doc(opening: &str) -> String {
    let samples: Vec<Diagnostic> = samples().into_iter().chain(other_samples()).collect();
    let mut page = format!("{opening}{GENERATED}\n");
    for (variant, doc) in variant_docs() {
        let sample = samples
            .iter()
            .find(|sample| {
                let debug = format!("{sample:?}");
                debug.starts_with(&variant)
                    && !debug[variant.len()..].starts_with(char::is_alphanumeric)
            })
            .unwrap_or_else(|| panic!("no sample of Diagnostic::{variant}"));
        let severity = match sample.severity() {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let json = serde_json::to_value(sample).unwrap();
        let keys: Vec<&String> = json["data"].as_object().unwrap().keys().collect();
        let data = if keys.is_empty() {
            "`data` is `{}`.".to_owned()
        } else {
            format!("`data` holds {}.", listed(&keys))
        };
        page.push_str(&format!(
            "\n## {}\n\nSeverity `{severity}`. Group `{}`. {data}\n\n{}\n",
            sample.code(),
            sample.group().as_str(),
            markdown(&doc)
        ));
    }
    page.push_str(
        "\n## Each code's group\n\nThe scene reader's lint codes come last. [Groups](#groups) says what each group means.\n\n| Code | Group |\n| --- | --- |\n",
    );
    for (code, group) in orbe_engine::diagnostic::GROUPS {
        page.push_str(&format!("| `{code}` | `{}` |\n", group.as_str()));
    }
    page
}

/// `docs/engine/diagnostics.md` below its hand-written opening is what the `Diagnostic`
/// variants generate. `ORBE_BLESS=1`, as `scripts/bless.sh` sets it, rewrites it.
#[test]
fn diagnostics_doc_is_the_generated_one() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/engine/diagnostics.md");
    let mut committed = std::fs::read_to_string(&path).unwrap();
    let at = committed
        .find(GENERATED)
        .expect("docs/engine/diagnostics.md has lost its generated line");
    let generated = diagnostics_doc(&committed[..at]);
    if std::env::var_os("ORBE_BLESS").is_some() {
        std::fs::write(&path, &generated).unwrap();
        committed = std::fs::read_to_string(&path).unwrap();
    }
    assert!(
        committed == generated,
        "docs/engine/diagnostics.md is not the page the Diagnostic variants generate; run scripts/bless.sh"
    );
}

#[test]
fn refs_and_time_follow_the_variant() {
    let found = samples();
    for diagnostic in &found {
        let code = diagnostic.code();
        if code.starts_with("solver.") || code == "rating.current" {
            assert_eq!(diagnostic.at(), Some(Time::ZERO));
        } else if code == "rating.power" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(5)));
        } else if code == "chip.unsettled" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(3_000)));
        } else if code == "chip.protocol" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(4_000)));
        } else if code == "chip.input_level" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(4_500)));
        } else if code == "net.slow_edge" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(5_000)));
        } else if code == "net.undriven" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(5_500)));
        } else if code == "chip.link_miswired" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(6_000)));
        } else if code == "chip.link_unsupported" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(7_000)));
        } else if code == "chip.unmodeled_feature" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(4_100)));
        } else if code == "chip.supply_low" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(4_200)));
        } else if code == "chip.link_levels" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(7_500)));
        } else if code == "rating.supply_low" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(8_500)));
        } else if code == "rating.supply_reversed" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(8_700)));
        } else if code == "regulator.current_limit" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(8_000)));
        } else if code == "mosfet.body_diode" {
            assert_eq!(diagnostic.at(), Some(Time::from_ps(9_500)));
        } else if let Some(i) = [
            "network.http",
            "network.tls",
            "network.dns",
            "network.join",
            "network.unreachable",
        ]
        .iter()
        .position(|network| *network == code)
        {
            assert_eq!(
                diagnostic.at(),
                Some(Time::from_ps(11_000 + 1_000 * i as u64))
            );
        } else {
            assert_eq!(diagnostic.at(), None);
        }
    }
    assert!(by_code(&found, "netlist.syntax").refs().is_empty());
    assert!(by_code(&found, "netlist.version").refs().is_empty());
    assert!(by_code(&found, "netlist.name").refs().is_empty());
    assert_eq!(
        by_code(&found, "netlist.duplicate").refs(),
        vec!["#r1".parse().unwrap()]
    );
    assert_eq!(
        by_code(&found, "netlist.unknown_net").refs(),
        vec!["#r2.pin.b".parse().unwrap()]
    );
    assert_eq!(
        by_code(&found, "netlist.pins").refs(),
        vec!["#r1".parse().unwrap()]
    );
    assert_eq!(
        by_code(&found, "netlist.unit").refs(),
        vec!["#r1".parse().unwrap()]
    );
    assert_eq!(
        by_code(&found, "netlist.value").refs(),
        vec!["#r1".parse().unwrap()]
    );
    assert!(by_code(&found, "netlist.ground").refs().is_empty());
    assert_eq!(
        by_code(&found, "net.floating").refs(),
        vec!["#net.isle".parse().unwrap()]
    );
    let no_supply = serde_json::to_string(by_code(&found, "scene.no_supply")).unwrap();
    assert!(
        no_supply.contains(
            r##""severity":"warning","refs":["#u1"],"t_ps":null,"message":"#u1 has no supply: no source reaches its VCC or AVCC, so it stays off and its firmware will not run","data":{"pins":["VCC","AVCC"]}"##
        ),
        "{no_supply}"
    );
    assert_eq!(
        by_code(&found, "solver.singular").refs(),
        vec!["#v2".parse().unwrap()]
    );
    assert_eq!(
        by_code(&found, "solver.nonfinite").refs(),
        vec!["#r1".parse().unwrap()]
    );
    assert!(by_code(&found, "solver.too_large").refs().is_empty());
    assert!(by_code(&found, "solver.step_limit").refs().is_empty());
    let step_limit = serde_json::to_string(by_code(&found, "solver.step_limit")).unwrap();
    assert!(
        step_limit.contains(
            r#""refs":[],"t_ps":0,"message":"the run accepted 100000000 steps, its limit; dense switch or source schedules cost steps, not rows","data":{"limit":100000000}"#
        ),
        "{step_limit}"
    );
    assert!(by_code(&found, "solver.step_work").refs().is_empty());
    let step_work = serde_json::to_string(by_code(&found, "solver.step_work")).unwrap();
    assert!(
        step_work.contains(
            r#""refs":[],"t_ps":0,"message":"one step took more than 1073741824 solver operations, its limit; the circuit is too large or too stiff to step","data":{"limit":1073741824}"#
        ),
        "{step_work}"
    );
    let too_large = serde_json::to_string(by_code(&found, "solver.too_large")).unwrap();
    assert!(
        too_large.contains(r#""message":"4097 unknowns exceeds the solver limit of 4096""#),
        "{too_large}"
    );
    assert!(
        too_large.contains(r#""data":{"limit":4096,"unknowns":4097}"#),
        "{too_large}"
    );
    assert_eq!(
        by_code(&found, "solver.convergence").refs(),
        vec!["#led1".parse().unwrap()]
    );
    let convergence = serde_json::to_string(by_code(&found, "solver.convergence")).unwrap();
    assert!(
        convergence.contains(r#""data":{"gmin":null,"iterations":1310,"source_scale":0.75}"#),
        "{convergence}"
    );
    assert_eq!(
        by_code(&found, "rating.current").refs(),
        vec!["#led1.i".parse().unwrap()]
    );
    let current = serde_json::to_string(by_code(&found, "rating.current")).unwrap();
    assert!(
        current.contains(
            r##""message":"#led1.i peaks at 0.5 A, over its 0.03 A rating","data":{"average":null,"held_ps":null,"limit":0.03,"now":false,"over_ps":null,"peak":0.5,"peak_ps":0,"sample":0.5,"tau_ps":null}"##
        ),
        "{current}"
    );
    let schedule = serde_json::to_string(by_code(&found, "netlist.schedule")).unwrap();
    assert!(
        schedule.contains(
            r##""refs":["#sw1"],"t_ps":null,"message":"#sw1 events[1] is less than 2000 ps after the previous event and its bounce window","data":{"event":1,"rule":"too_close"}"##
        ),
        "{schedule}"
    );
    let analysis = serde_json::to_string(by_code(&found, "netlist.analysis")).unwrap();
    assert!(
        analysis.contains(
            r#""refs":[],"t_ps":null,"message":"analysis max_step_ps is 999; it must be at least 1000","data":{"field":"max_step_ps","rule":"step_under_1ns","value":999}"#
        ),
        "{analysis}"
    );
    let rows = serde_json::to_string(by_code(&found, "trace.too_large")).unwrap();
    assert!(
        rows.contains(
            r#""severity":"error","refs":[],"t_ps":null,"message":"the grid gives 5 rows; the trace holds 4 rows of 2 columns; raise grid_ps or shorten stop_ps","data":{"columns":2,"limit":4,"rows":5}"#
        ),
        "{rows}"
    );
    let unsettled = serde_json::to_string(by_code(&found, "chip.unsettled")).unwrap();
    assert_eq!(
        unsettled,
        r##"{"code":"chip.unsettled","severity":"error","refs":["#u1","#u2"],"t_ps":3000,"message":"the chips kept changing state for 8 solves at 3000 ps","data":{"rounds":8}}"##
    );
    let protocol = serde_json::to_string(by_code(&found, "chip.protocol")).unwrap();
    assert_eq!(
        protocol,
        r##"{"code":"chip.protocol","severity":"warning","refs":["#lcd1"],"t_ps":4000,"message":"#lcd1 dropped a transfer that broke rule command at 4000 ps, the first time","data":{"rule":"command"}}"##
    );
    let miswired = serde_json::to_string(by_code(&found, "chip.link_miswired")).unwrap();
    assert_eq!(
        miswired,
        r##"{"code":"chip.link_miswired","severity":"warning","refs":["#lcd1"],"t_ps":6000,"message":"#lcd1 dropped an SPI transaction from #rp1 whose data lanes are not on its own data pins at 6000 ps, the first time","data":{"sender":"rp1"}}"##
    );
    let unsupported = serde_json::to_string(by_code(&found, "chip.link_unsupported")).unwrap();
    assert_eq!(
        unsupported,
        r##"{"code":"chip.link_unsupported","severity":"error","refs":["#u1.pin.GPIO4","#r1.pin.a"],"t_ps":7000,"message":"#u1.pin.GPIO4 sent a pulse record from RMT at 7000 ps, but its net reaches #r1.pin.a, which does not take pulse records there; the model sends RMT output as records rather than pin edges, so the data line may carry only resistors between the pin and the pixel's data input","data":{"kind":"pulses","peripheral":"RMT"}}"##
    );
    let levels = serde_json::to_string(by_code(&found, "chip.link_levels")).unwrap();
    assert_eq!(
        levels,
        r##"{"code":"chip.link_levels","severity":"warning","refs":["#u1.pin.GPIO38","#led.pin.DIN","#net.led_din"],"t_ps":7500,"message":"#u1.pin.GPIO38 sent a pulse record from RMT at 7500 ps, but #led.pin.DIN on #net.led_din sees its high at 1.25 V, at or under the 2.31 V it reads as high, so it ignores the data, as the part ignores a level it cannot read; warned once per input and level","data":{"kind":"pulses","level":"high","limit":"vih","limit_volts":2.31,"peripheral":"RMT","volts":1.245283}}"##
    );
    let waveform = serde_json::to_string(by_code(&found, "netlist.waveform")).unwrap();
    assert!(
        waveform.contains(
            r##""refs":["#i1"],"t_ps":null,"message":"#i1 current.width_ps is 1500; two jumps must be at least 2000 ps apart","data":{"field":"current.width_ps","rule":"too_close","value":1500}"##
        ),
        "{waveform}"
    );
    let power = serde_json::to_string(by_code(&found, "rating.power")).unwrap();
    assert!(
        power.contains(
            r##""refs":["#r1.p"],"t_ps":5,"message":"#r1.p averages 3 W with a 10.2 ms time constant while it is 3.25 W, over its 0.25 W rating for 4 ps","data":{"average":"mean","held_ps":null,"limit":0.25,"now":false,"over_ps":4,"peak":3.0,"peak_ps":7,"sample":3.25,"tau_ps":10200000000}"##
        ),
        "{power}"
    );
    let supply_low = serde_json::to_string(by_code(&found, "rating.supply_low")).unwrap();
    assert_eq!(
        supply_low,
        r##"{"code":"rating.supply_low","severity":"warning","refs":["#u1.pin.VDD"],"t_ps":8500,"message":"#u1.pin.VDD supply drops to 1.54 V over the chip's ground, below its 1.71 V minimum for 2000 ps","data":{"limit":1.71,"over_ps":2000,"peak_ps":9500,"voltage":1.542}}"##
    );
    let reg_limit = serde_json::to_string(by_code(&found, "regulator.current_limit")).unwrap();
    assert_eq!(
        reg_limit,
        r##"{"code":"regulator.current_limit","severity":"warning","refs":["#u1.pin.out"],"t_ps":8000,"message":"#u1.pin.out regulator output can give 0.03 A at 3.3 V; the circuit asks for more, so it is giving 0.03 A and has dropped as low as 3 V for 2000 ps","data":{"current":0.030007,"limit":0.03,"over_ps":2000,"peak_ps":9000,"target":3.3,"voltage":3.003}}"##
    );
    let body_diode = serde_json::to_string(by_code(&found, "mosfet.body_diode")).unwrap();
    assert_eq!(
        body_diode,
        r##"{"code":"mosfet.body_diode","severity":"warning","refs":["#m1"],"t_ps":9500,"message":"#m1 source sits 3.3 V above drain, past its 0.8 V body diode forward voltage; the body diode is not simulated, so a real part would conduct from source to drain for 2000000 ps","data":{"channel":"nmos","forward_voltage":0.8,"over_ps":2000000,"peak":3.304,"peak_ps":10500}}"##
    );
    let dns = serde_json::to_string(by_code(&found, "network.dns")).unwrap();
    assert_eq!(
        dns,
        r##"{"code":"network.dns","severity":"warning","refs":["#board"],"t_ps":13000,"message":"#board looked up `example.com`, which the network's DNS does not answer, at 13000 ps, breaking rule unknown_name, the first time","data":{"name":"example.com","part":"#board","rule":"unknown_name"}}"##
    );
    let join = serde_json::to_string(by_code(&found, "network.join")).unwrap();
    assert_eq!(
        join,
        r##"{"code":"network.join","severity":"warning","refs":[],"t_ps":14000,"message":"a station failed the WPA2 handshake with reason 15 at 14000 ps, breaking rule password, the first time; the password the sketch passes to WiFi.begin is not the access point's","data":{"part":null,"rule":"password"}}"##
    );
    let unreachable = serde_json::to_string(by_code(&found, "network.unreachable")).unwrap();
    assert_eq!(
        unreachable,
        r##"{"code":"network.unreachable","severity":"warning","refs":["#board"],"t_ps":15000,"message":"#board sent to 8.8.8.8, which no host on the network answers, at 15000 ps, breaking rule unreachable, the first time; the router forwards nothing, so reach a server by a name in the network's hosts","data":{"ip":"8.8.8.8","part":"#board","rule":"unreachable"}}"##
    );
    let refused = Diagnostic::NetworkHttp {
        at: Time::from_ps(16_000),
        method: "POST".into(),
        host: "plain.orbe.test".into(),
        path: "/readings".into(),
        status: 501,
    };
    assert_eq!(
        serde_json::to_string(&refused).unwrap(),
        r##"{"code":"network.http","severity":"warning","refs":[],"t_ps":16000,"message":"POST plain.orbe.test/readings got 501, breaking rule refused_request at 16000 ps, the first time","data":{"host":"plain.orbe.test","method":"POST","path":"/readings","rule":"refused_request","status":501}}"##
    );
}

/// A sustained rating over now names its last sample, to 3 significant digits, and how long that
/// sample would hold before the filter crosses, to 2. Its `t_ps` is when the samples went over.
#[test]
fn a_rating_over_now_names_its_sample_and_how_long_it_would_hold() {
    let now = Diagnostic::RatingPower(Box::new(Excursion {
        quantity: "#r1.p".parse().unwrap(),
        limit: 0.25,
        peak: 0.19393,
        peak_at: Time::from_ps(2_000_000_001),
        first: Time::from_ps(1),
        over_ps: Some(2_000_000_000),
        basis: Basis::Sustained {
            tau_ps: 10_200_000_000,
            average: Average::Mean,
        },
        sample: 0.9894505454260112,
        held_ps: std::num::NonZeroU64::new(578_337_123),
        characterized: false,
        limited: false,
    }));
    assert!(now.over_now());
    assert_eq!(
        serde_json::to_string(&now).unwrap(),
        r##"{"code":"rating.power","severity":"warning","refs":["#r1.p"],"t_ps":1,"message":"#r1.p is 0.989 W now, over its 0.25 W rating; it warns if held about 580000000 ps","data":{"average":"mean","held_ps":578337123,"limit":0.25,"now":true,"over_ps":2000000000,"peak":0.19393,"peak_ps":2000000001,"sample":0.9894505454260112,"tau_ps":10200000000}}"##
    );
}

#[test]
fn a_failed_restart_names_its_edge_and_keeps_the_operating_point_data() {
    let restart = Diagnostic::SolverConvergence {
        at: Time::from_ps(1_000_000),
        unknown: part("led1"),
        iterations: 12,
        gmin: None,
        source_scale: 0.0,
        solve: Solve::Ladder,
    };
    let text = serde_json::to_string(&restart).unwrap();
    assert!(
        text.contains(
            r##""t_ps":1000000,"message":"Newton did not converge at #led1 after 12 iterations in the restart solve at 1000000 ps; source stepping reached 0","data":{"gmin":null,"iterations":12,"source_scale":0.0}"##
        ),
        "{text}"
    );
}

#[test]
fn a_failed_time_step_adds_its_step_to_the_operating_point_data() {
    let step = Diagnostic::SolverConvergence {
        at: Time::from_ps(2_000_000_000),
        unknown: part("led1"),
        iterations: 50,
        gmin: None,
        source_scale: 1.0,
        solve: Solve::Step { step_ps: 1 },
    };
    let text = serde_json::to_string(&step).unwrap();
    assert!(
        text.contains(
            r##""t_ps":2000000000,"message":"Newton did not converge at #led1 after 50 iterations; the time step halved to 1 ps","data":{"gmin":null,"iterations":50,"source_scale":1.0,"step_ps":1}"##
        ),
        "{text}"
    );
}

#[test]
fn json_uses_the_catalog_field_order() {
    let found = samples();
    let unknown = by_code(&found, "netlist.unknown_net");
    let text = serde_json::to_string(unknown).unwrap();
    assert!(text.starts_with(
        r##"{"code":"netlist.unknown_net","severity":"error","refs":["#r2.pin.b"],"t_ps":null,"##
    ));
    assert!(
        text.contains(r##""message":"pin #r2.pin.b names net `gnd2`, which is not in `nets`""##)
    );
    assert!(text.ends_with(r#""data":{"net":"gnd2"}}"#));

    let unit = by_code(&found, "netlist.unit");
    let text = serde_json::to_string(unit).unwrap();
    assert!(text.contains(
        r##""message":"#r1 resistance is in `kohm`; it must be in `ohm` (SI base units)""##
    ));
    assert!(text.contains(r#""data":{"expected":"ohm","field":"resistance","found":"kohm"}"#));
}

#[test]
fn a_value_message_uses_the_same_characters_as_data_value() {
    for rule in [
        ValueRule::Positive,
        ValueRule::FiniteReciprocal,
        ValueRule::FiniteJunction,
        ValueRule::BounceRoom,
        ValueRule::NonNegative,
        ValueRule::BelowOne,
        ValueRule::AboveResistance,
        ValueRule::AboveDrop,
    ] {
        let diagnostic = Diagnostic::NetlistValue {
            part: part("d1"),
            field: "saturation_current".into(),
            value: 1e-308,
            rule,
        };
        let text = serde_json::to_string(&diagnostic).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let number = doc["data"]["value"].to_string();
        let message = doc["message"].as_str().unwrap();
        assert!(
            message.contains(&format!("is {number};")),
            "{rule:?} {message} vs {number}"
        );
        assert!(!message.contains("000000"), "{rule:?} {message}");
    }
}

/// The message and `data` of an `esp32s3` refusal, as JSON.
fn chip_json(diagnostic: Diagnostic) -> (String, serde_json::Value) {
    let doc = serde_json::to_value(&diagnostic).unwrap();
    assert_eq!(doc["severity"], serde_json::json!(diagnostic.severity()));
    (
        doc["message"].as_str().unwrap().to_string(),
        doc["data"].clone(),
    )
}

#[test]
fn an_esp32s3_refusal_names_its_reason_in_its_message_and_data() {
    let at = Time::from_ps(5);
    let (message, data) = chip_json(Diagnostic::ChipFlashCommand {
        part: part("u1"),
        at,
        command: Some(0x31),
        reason: FlashRefusal::StatusWrite,
        pc: 0x4200_0010,
        app: false,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 sent the flash the status write command 0x31 at 0x42000010, which could lock the flash, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "command": 0x31, "pc": 0x4200_0010, "reason": "status_write", "symbol": null })
    );
    let (message, data) = chip_json(Diagnostic::ChipFlashCommand {
        part: part("u1"),
        at,
        command: Some(0x02),
        reason: FlashRefusal::Busy,
        pc: 0x4200_0010,
        app: true,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 sent the flash command 0x02 while a program or erase was in progress at 0x42000010 on the APP CPU, which the flash does not allow, at 5 ps"
    );
    assert_eq!(data["reason"], "busy");
    let (message, data) = chip_json(Diagnostic::ChipFlashCommand {
        part: part("u1"),
        at,
        command: None,
        reason: FlashRefusal::StartBits,
        pc: 0x10,
        app: false,
        symbol: Some("main".into()),
    });
    assert_eq!(
        message,
        "#u1 started more than one SPI1 command in one write at 0x00000010 in main, which the model does not run, at 5 ps"
    );
    assert_eq!(data["reason"], "start_bits");
    let (message, data) = chip_json(Diagnostic::ChipFlashCommand {
        part: part("u1"),
        at,
        command: Some(0x03),
        reason: FlashRefusal::Cs,
        pc: 0x4200_0020,
        app: true,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 sent the flash command 0x03 with CS0 disabled or CS1 enabled at 0x42000020 on the APP CPU, which the model does not run, at 5 ps"
    );
    assert_eq!(data["reason"], "cs");

    let setting = |setting, peripheral| Diagnostic::ChipUnsupportedSetting {
        part: part("u1"),
        at,
        peripheral,
        setting,
        pc: 0x10,
        app: false,
        symbol: None,
    };
    let (message, data) = chip_json(setting(Setting::Transfer("dma"), "SPI2"));
    assert_eq!(
        message,
        "#u1 started a SPI2 transfer with setting dma at 0x00000010, which the model does not run, at 5 ps"
    );
    assert_eq!(data["setting"], "dma");
    let (message, data) = chip_json(setting(Setting::Interrupt, "GDMA"));
    assert_eq!(
        message,
        "#u1 enabled a GDMA interrupt at 0x00000010, which the model never raises, at 5 ps"
    );
    assert_eq!(data["setting"], "interrupt");
    let (message, data) = chip_json(setting(Setting::Register("clock_off"), "GDMA"));
    assert_eq!(
        message,
        "#u1 set GDMA clock_off at 0x00000010, which the model does not run, at 5 ps"
    );
    assert_eq!(
        (&data["peripheral"], &data["setting"]),
        (&serde_json::json!("GDMA"), &serde_json::json!("clock_off"))
    );
    let reset = Setting::Register("reset_while_sending");
    let (message, data) = chip_json(setting(reset, "GDMA"));
    assert_eq!(
        message,
        "#u1 set GDMA reset_while_sending at 0x00000010, which the model does not run; ESP-IDF sets GDMA's reset when it restarts or panics, so the console holds any panic text, at 5 ps"
    );
    assert_eq!(data["setting"], "reset_while_sending");
    let (message, _) = chip_json(setting(reset, "SPI2"));
    assert_eq!(
        message,
        "#u1 set SPI2 reset_while_sending at 0x00000010, which the model does not run, at 5 ps"
    );
    let (message, data) = chip_json(Diagnostic::ChipHalted {
        part: part("u1"),
        at,
        pc: 0x10,
        app: false,
        symbol: Some("panic_abort+0x4".into()),
    });
    assert_eq!(
        message,
        "#u1 halted at 0x00000010 in panic_abort+0x4, a jump to itself that no interrupt or watchdog can leave, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "pc": 0x10, "symbol": "panic_abort+0x4" })
    );
    let (message, data) = chip_json(Diagnostic::ChipHalted {
        part: part("u1"),
        at,
        pc: 0x10,
        app: true,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 halted at 0x00000010 on the APP CPU, a jump to itself that no interrupt or watchdog can leave, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "core": "app", "pc": 0x10, "symbol": null })
    );
    let (message, data) = chip_json(setting(
        Setting::Unsimulated("the pulse counter that encoder libraries use"),
        "PCNT",
    ));
    assert_eq!(
        message,
        "#u1 used PCNT, the pulse counter that encoder libraries use, at 0x00000010, which the model does not simulate, at 5 ps"
    );
    assert_eq!(
        (&data["peripheral"], &data["setting"]),
        (
            &serde_json::json!("PCNT"),
            &serde_json::json!("unsimulated")
        )
    );
    let (message, data) = chip_json(setting(Setting::Sleep, "RTC_CNTL"));
    assert_eq!(
        message,
        "#u1 put the chip to sleep at 0x00000010, which the model does not run, at 5 ps"
    );
    assert_eq!(data["peripheral"], "RTC_CNTL");
    let (message, data) = chip_json(setting(Setting::Register("pin_hold"), "RTC_CNTL"));
    assert_eq!(
        message,
        "#u1 enabled pin hold (gpio_hold_en) at 0x00000010, which the model does not run, at 5 ps"
    );
    assert_eq!(
        (&data["peripheral"], &data["setting"]),
        (
            &serde_json::json!("RTC_CNTL"),
            &serde_json::json!("pin_hold")
        )
    );
    let (message, data) = chip_json(setting(Setting::Register("flash_quad_pin"), "GPIO9"));
    assert_eq!(
        message,
        "#u1 took GPIO9, a pin that carries the flash's data only when it is read on four lines, for another use at 0x00000010, which the model does not run, since the flash decides what comes next; a real board runs on when it reads its flash on two lines or one and that flash's quad enable (QE) bit is set, and can stop otherwise, so use another pin, at 5 ps"
    );
    assert_eq!(data["peripheral"], "GPIO9");

    let restart = |reason| Diagnostic::ChipFaultRestart {
        part: part("u1"),
        at,
        reason,
        pc: 0x10,
        app: false,
        symbol: None,
    };
    let (message, data) = chip_json(restart(ResetReason::Panic));
    assert_eq!(
        message,
        "#u1 reset itself at 0x00000010 after a panic, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "pc": 0x10, "reason": "panic", "symbol": null })
    );
    let (message, data) = chip_json(restart(ResetReason::Unreadable));
    assert_eq!(
        message,
        "#u1 reset itself at 0x00000010 with no reset reason the model can read, at 5 ps"
    );
    assert_eq!(data["reason"], "unreadable");

    let strap = |pin, high| Diagnostic::ChipStrap {
        part: part("u1"),
        at,
        pin,
        high,
    };
    let (message, data) = chip_json(strap("GPIO12", true));
    assert_eq!(
        message,
        "#u1 came out of reset with its strapping pin GPIO12 high, so its flash gets 1.8 V in place of 3.3 V and the chip does not start, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "level": "high", "pin": "GPIO12" })
    );
    let (message, data) = chip_json(strap("GPIO0", false));
    assert_eq!(
        message,
        "#u1 came out of reset with its strapping pin GPIO0 low, so it waits for a download over serial in place of starting the program in its flash, at 5 ps"
    );
    assert_eq!(data, serde_json::json!({ "level": "low", "pin": "GPIO0" }));

    let (message, data) = chip_json(Diagnostic::ChipPowerOnRestart {
        part: part("u1"),
        at,
    });
    assert_eq!(
        message,
        "#u1 supply returned at 5 ps; power-on restart of the ESP32-S3 is not simulated yet"
    );
    assert_eq!(data, serde_json::json!({}));

    let crash = |kind, app, pc, symbol: Option<&str>, times| {
        chip_json(Diagnostic::ChipCrashed {
            part: part("u1"),
            at,
            kind,
            pc,
            app,
            symbol: symbol.map(str::to_string),
            times,
        })
    };
    let kind = Crash::Exception("LoadProhibited");
    let (message, data) = crash(kind, true, Some(0x4200_1aeb), Some("setup+0x1f"), 3);
    assert_eq!(
        message,
        "#u1 crashed with LoadProhibited at 0x42001aeb in setup+0x1f on the APP CPU at 5 ps, and 2 more times since; it read an address it may not read, as through a null pointer, and the panic text on its console has the backtrace"
    );
    assert_eq!(
        data,
        serde_json::json!({
            "core": "app",
            "kind": "LoadProhibited",
            "pc": 0x4200_1aeb,
            "symbol": "setup+0x1f",
            "times": 3,
        })
    );
    let kind = Crash::Exception("InstructionFetchError");
    let (message, _) = crash(kind, true, Some(0x3fc9_6ad8), None, 1);
    assert_eq!(
        message,
        "#u1 crashed with InstructionFetchError at 0x3fc96ad8 on the APP CPU at 5 ps; it ran on at an address that holds data, as through an overwritten function pointer, and the panic text on its console has the backtrace"
    );
    let (message, data) = crash(Crash::StackCanary, false, Some(0x4200_1aeb), None, 2);
    assert_eq!(
        message,
        "#u1 crashed with StackCanary at 0x42001aeb on the PRO CPU at 5 ps, and once more since; a task stored past the end of its stack, and the panic text on its console has the backtrace"
    );
    assert_eq!(data["core"], serde_json::Value::Null);
    let (message, data) = crash(Crash::TaskWatchdog, false, None, None, 1);
    assert_eq!(
        message,
        "#u1 crashed with TaskWatchdog at 5 ps; a task kept the idle task from running for too long, and the panic text on its console has the backtrace"
    );
    assert_eq!(data["pc"], serde_json::Value::Null);

    let (message, data) = chip_json(Diagnostic::ChipStackOverflow {
        part: part("u1"),
        at,
        sp: 0xff,
        pc: 0x10,
        symbol: Some("loop".into()),
    });
    assert_eq!(
        message,
        "#u1 moved its stack pointer to 0x00ff, under its RAM, at 0x00000010 in loop at 5 ps; the sketch's stack ran out of RAM and its pushes overwrite the I/O registers, so use less RAM, such as fewer or smaller arrays and strings"
    );
    assert_eq!(
        data,
        serde_json::json!({ "sp": 0xff, "pc": 0x10, "symbol": "loop" })
    );

    let (message, data) = chip_json(Diagnostic::ChipUnmappedLoad {
        part: part("u1"),
        at,
        address: 0x3c01_0000,
        pc: 0x10,
        app: false,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 loaded from 0x3c010000 at 0x00000010, where the MMU maps no flash, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "address": 0x3c01_0000, "pc": 0x10, "symbol": null })
    );

    let (message, data) = chip_json(Diagnostic::ChipPsramPastEnd {
        part: part("u1"),
        at,
        address: 0x3c05_0000,
        write: false,
        pc: 0x10,
        app: false,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 loaded from 0x3c050000 at 0x00000010, which is past the 8 MB PSRAM and not modelled, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({
            "address": 0x3c05_0000u32,
            "pc": 0x10,
            "symbol": null,
            "write": false,
        })
    );
    let (message, data) = chip_json(Diagnostic::ChipPsramPastEnd {
        part: part("u1"),
        at,
        address: 0x3c05_0000,
        write: true,
        pc: 0x14,
        app: true,
        symbol: Some("app_main+0x8".into()),
    });
    assert_eq!(
        message,
        "#u1 stored to 0x3c050000 at 0x00000014 in app_main+0x8 on the APP CPU, which is past the 8 MB PSRAM and not modelled, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({
            "address": 0x3c05_0000u32,
            "core": "app",
            "pc": 0x14,
            "symbol": "app_main+0x8",
            "write": true,
        })
    );

    let register = |kept| Diagnostic::ChipUnmodeledRegister {
        part: part("u1"),
        at,
        address: 0x600c_0020,
        register: "SYSTEM+0x20".into(),
        pc: 0x10,
        app: false,
        symbol: None,
        write: true,
        kept,
    };
    let (message, kept) = chip_json(register(true));
    let (dropped, data) = chip_json(register(false));
    assert_eq!(
        message,
        "#u1 wrote SYSTEM+0x20 at 0x600c0020, whose effect the model does not run, at 5 ps from 0x00000010"
    );
    assert_eq!(
        dropped,
        "#u1 wrote SYSTEM+0x20 at 0x600c0020, which the model does not keep, first at 5 ps from 0x00000010"
    );
    assert_eq!(
        data,
        serde_json::json!({
            "address": 0x600c_0020u32,
            "kept": false,
            "pc": 0x10,
            "register": "SYSTEM+0x20",
            "symbol": null,
            "write": true,
        })
    );
    assert_eq!(kept["kept"], true);

    let (message, data) = chip_json(Diagnostic::ChipUnmodeledRegister {
        part: part("u1"),
        at,
        address: 0x600c_0020,
        register: "SYSTEM+0x20".into(),
        pc: 0x10,
        app: true,
        symbol: None,
        write: false,
        kept: false,
    });
    assert_eq!(
        message,
        "#u1 read SYSTEM+0x20 at 0x600c0020, which the model does not keep, first at 5 ps from 0x00000010 on the APP CPU"
    );
    assert_eq!(data["core"], "app");
    let (message, data) = chip_json(Diagnostic::ChipUnmappedFetch {
        part: part("u1"),
        at,
        pc: 0x4000_0400,
        app: true,
        symbol: None,
    });
    assert_eq!(
        message,
        "#u1 fetched code at 0x40000400 on the APP CPU, where the model maps no memory, at 5 ps"
    );
    assert_eq!(
        data,
        serde_json::json!({ "core": "app", "pc": 0x4000_0400u32, "symbol": null })
    );
}
