//! The TWI with its bus armed as records, against the same transfers on its edges. `TWBR` 12
//! gives `T` = 40 cycles, as in `twi.rs`.

use orbe_mcu::{I2cHold, I2cOp};
use orbe_microchip::{Cpu, FuseBytes, I2cNote, ResetKind, TwiEdge, test_hooks};

use crate::common::i2c::{Line, Peer, SCL, SDA};

const TWBR: u16 = 0x00B8;
const TWDR: u16 = 0x00BB;
const TWCR: u16 = 0x00BC;
const TWINT: u8 = 1 << 7;
const TWEA: u8 = 1 << 6;
const TWSTA: u8 = 1 << 5;
const TWSTO: u8 = 1 << 4;
const TWEN: u8 = 1 << 2;
const T: u64 = 40;

/// Any clock runs, and a target's SDA change lands 300 ns after its SCL fall.
const HOLD: I2cHold = I2cHold {
    min_low_ps: 0,
    target_hold_ps: 300_000,
};

fn machine() -> Cpu {
    let mut cpu = Cpu::new();
    let fuses = FuseBytes::CRYSTAL;
    cpu.set_fuses(fuses.low, fuses.high, fuses.extended);
    cpu.load_words(&vec![0x0000; 60_000]);
    cpu.poke(TWBR, 12);
    cpu
}

/// A target at address 8 that takes records. It ACKs its address and each written byte, and
/// sends `reads` in turn.
struct Target {
    ops: Vec<(u64, Vec<I2cOp>)>,
    edges: Vec<TwiEdge>,
    reads: Vec<u8>,
    addressed: bool,
}

impl Target {
    fn run(&mut self, cpu: &mut Cpu, peer: &mut Peer, cycle: u64) {
        while cpu.cycles() < cycle {
            let next = cpu.cycles() + 1;
            peer.run(cpu, next);
            for out in test_hooks::take_i2c_records(cpu, next) {
                let answer = match out.ops.last() {
                    Some(&I2cOp::Write(byte)) if out.ops.contains(&I2cOp::Start) => {
                        self.addressed = byte >> 1 == 8;
                        Some(if self.addressed { 0x00 } else { 0xFF })
                    }
                    Some(I2cOp::Write(_)) => Some(if self.addressed { 0x00 } else { 0xFF }),
                    Some(I2cOp::Read) => Some(self.reads.remove(0)),
                    _ => None,
                };
                self.edges.extend(&out.edges);
                self.ops.push((out.end, out.ops));
                if let Some(byte) = answer {
                    test_hooks::i2c_answered(cpu, byte);
                }
            }
        }
    }
}

/// START, SLA+W 8, data 0x78, repeated START, SLA+R 8, a byte with NACK, STOP: each phase's
/// end and what it was.
fn transfer(cpu: &mut Cpu, mut run: impl FnMut(&mut Cpu, u64)) -> Vec<(u64, I2cNote)> {
    let mut step = |cpu: &mut Cpu, twdr: Option<u8>, flags: u8, cycles: u64| {
        if let Some(byte) = twdr {
            cpu.poke(TWDR, byte);
        }
        let at = cpu.cycles();
        cpu.poke(TWCR, TWEN | TWINT | flags);
        run(cpu, at + cycles);
    };
    step(cpu, None, TWSTA | TWEA, 2 * T);
    step(cpu, Some(8 << 1), TWEA, 10 * T);
    step(cpu, Some(0x78), TWEA, 10 * T);
    step(cpu, None, TWSTA | TWEA, 2 * T);
    step(cpu, Some((8 << 1) | 1), TWEA, 10 * T);
    step(cpu, None, 0, 10 * T);
    step(cpu, None, TWSTO, 2 * T);
    std::iter::from_fn(|| cpu.take_i2c())
        .map(|stamp| (stamp.at, stamp.note))
        .collect()
}

#[test]
fn a_transfer_as_records_ends_each_phase_where_its_edges_do_and_moves_no_pad() {
    let mut edges = machine();
    let mut peer = Peer::at(&mut edges, 8);
    peer.reads.push_back(0x5A);
    let on_edges = transfer(&mut edges, |cpu, cycle| peer.run(cpu, cycle));
    assert_eq!(peer.received, [0x78]);

    let mut records = machine();
    records.hold_i2c(Some(HOLD));
    let mut idle = Peer::new(&mut records);
    let mut target = Target {
        ops: Vec::new(),
        edges: Vec::new(),
        reads: vec![0x5A],
        addressed: false,
    };
    let as_records = transfer(&mut records, |cpu, cycle| target.run(cpu, &mut idle, cycle));
    assert_eq!(as_records, on_edges);
    assert!(idle.edges.is_empty(), "{:?}", idle.edges);
    assert!(!Peer::twi_pulls(&records, SDA) && !Peer::twi_pulls(&records, SCL));
    // The records keep every SCL edge the bus made on its edges, on the same cycle.
    let scl = |edges: &mut dyn Iterator<Item = (u64, bool)>| edges.collect::<Vec<_>>();
    assert_eq!(
        scl(&mut (target.edges.iter())
            .filter(|edge| edge.scl)
            .map(|edge| (edge.cycle, edge.high))),
        scl(&mut (peer.edges.iter())
            .filter(|edge| edge.line == Line::Scl)
            .map(|edge| (edge.at, edge.high))),
    );
    // The target's SDA changes land its hold after the SCL fall that starts them.
    assert!(
        (target.edges.iter())
            .filter(|edge| edge.after_ps > 0)
            .all(|edge| edge.after_ps == HOLD.target_hold_ps && !edge.scl)
    );
    let ops: Vec<Vec<I2cOp>> = target.ops.into_iter().map(|(_, ops)| ops).collect();
    assert_eq!(
        ops,
        [
            vec![I2cOp::Start, I2cOp::Write(8 << 1)],
            vec![I2cOp::Write(0x78)],
            vec![I2cOp::Start, I2cOp::Write((8 << 1) | 1)],
            vec![I2cOp::Read],
            vec![I2cOp::MasterAck(false)],
            vec![I2cOp::Stop],
        ]
    );
    assert!(on_edges.iter().any(|(_, note)| matches!(
        note,
        I2cNote::Data {
            byte: 0x5A,
            write: false,
            ack: false
        }
    )));
}

#[test]
fn a_reset_keeps_the_arming() {
    let mut cpu = machine();
    cpu.hold_i2c(Some(HOLD));
    let mut idle = Peer::new(&mut cpu);
    test_hooks::reset_cpu(&mut cpu, ResetKind::External);
    cpu.poke(TWBR, 12);
    let mut target = Target {
        ops: Vec::new(),
        edges: Vec::new(),
        reads: Vec::new(),
        addressed: false,
    };
    let at = cpu.cycles();
    cpu.poke(TWCR, TWEN | TWINT | TWSTA | TWEA);
    target.run(&mut cpu, &mut idle, at + 2 * T);
    cpu.poke(TWDR, 8 << 1);
    let at = cpu.cycles();
    cpu.poke(TWCR, TWEN | TWINT | TWEA);
    target.run(&mut cpu, &mut idle, at + 10 * T);
    assert_eq!(target.ops.len(), 1, "{:?}", target.ops);
    assert!(idle.edges.is_empty(), "{:?}", idle.edges);
}

/// START, SLA+W 8 and its ACK, then `cut`, 40 cycles, and a START and SLA+W 8 again. A START's
/// stamp begins at its own SDA fall, not where the target let SDA go after the ACK.
fn cut_off(cpu: &mut Cpu, cut: impl Fn(&mut Cpu), mut run: impl FnMut(&mut Cpu, u64)) -> Vec<u64> {
    let mut start = |cpu: &mut Cpu| {
        cpu.poke(TWBR, 12);
        for (byte, flags, cycles) in [(None, TWSTA | TWEA, 2 * T), (Some(8 << 1), TWEA, 10 * T)] {
            if let Some(byte) = byte {
                cpu.poke(TWDR, byte);
            }
            let at = cpu.cycles();
            cpu.poke(TWCR, TWEN | TWINT | flags);
            run(cpu, at + cycles);
        }
    };
    start(cpu);
    cut(cpu);
    cpu.run_cycles(T);
    start(cpu);
    std::iter::from_fn(|| cpu.take_i2c())
        .map(|stamp| stamp.start)
        .collect()
}

fn target() -> Target {
    Target {
        ops: Vec::new(),
        edges: Vec::new(),
        reads: Vec::new(),
        addressed: false,
    }
}

#[test]
fn a_start_after_the_twi_was_turned_off_in_a_transfer_begins_at_its_own_edge() {
    let off = |cpu: &mut Cpu| cpu.poke(TWCR, 0);
    let mut edges = machine();
    let mut peer = Peer::at(&mut edges, 8);
    let on_edges = cut_off(&mut edges, off, |cpu, cycle| peer.run(cpu, cycle));
    assert_eq!(on_edges.len(), 4);

    let mut records = machine();
    records.hold_i2c(Some(HOLD));
    let mut idle = Peer::new(&mut records);
    let mut target = target();
    let as_records = cut_off(&mut records, off, |cpu, cycle| {
        target.run(cpu, &mut idle, cycle);
    });
    assert_eq!(as_records, on_edges);
}

/// A reset with SCL held low after a byte lets it go, so the records tell of a rise there.
#[test]
fn a_reset_in_a_transfer_lets_the_lines_go() {
    let mut cpu = machine();
    cpu.hold_i2c(Some(HOLD));
    let mut idle = Peer::new(&mut cpu);
    let mut target = target();
    let at = std::cell::Cell::new(0);
    let reset = |cpu: &mut Cpu| {
        at.set(cpu.cycles());
        test_hooks::reset_cpu(cpu, ResetKind::Watchdog);
    };
    cut_off(&mut cpu, reset, |cpu, cycle| {
        target.run(cpu, &mut idle, cycle);
    });
    let mut level = true;
    let mut rises = Vec::new();
    for edge in target.edges.iter().filter(|edge| edge.scl) {
        assert_ne!(edge.high, level, "{edge:?} is no change of SCL");
        level = edge.high;
        rises.extend(edge.high.then_some(edge.cycle));
    }
    assert!(rises.contains(&at.get()), "{rises:?} at {}", at.get());
}

/// START, SLA+R 8, the zero byte the target sends and `clocks` of it, then `cut`: what the last
/// record tells.
fn cut_in_a_read(clocks: u64, cut: impl Fn(&mut Cpu)) -> I2cOp {
    let mut cpu = machine();
    cpu.hold_i2c(Some(HOLD));
    let mut idle = Peer::new(&mut cpu);
    let mut target = target();
    target.reads = vec![0x00];
    for (byte, flags, cycles) in [
        (None, TWSTA, 2 * T),
        (Some((8 << 1) | 1), 0, 10 * T),
        (None, TWEA, clocks * T + T / 2),
    ] {
        if let Some(byte) = byte {
            cpu.poke(TWDR, byte);
        }
        let at = cpu.cycles();
        cpu.poke(TWCR, TWEN | TWINT | flags);
        target.run(&mut cpu, &mut idle, at + cycles);
    }
    assert!(cpu.runs_i2c_records());
    cut(&mut cpu);
    assert!(!cpu.runs_i2c_records(), "the bus goes on on its pins");
    let at = cpu.cycles();
    target.run(&mut cpu, &mut idle, at + T);
    let (_, ops) = target.ops.pop().unwrap();
    *ops.last().unwrap()
}

/// A target that sends a 0 as the chip lets the bus go still holds `SDA`. The last record says so,
/// and how far into the byte it is, for a cleared `TWEN` and for a reset.
#[test]
fn a_cut_in_a_read_byte_tells_where_the_target_holds_sda() {
    let off = |cpu: &mut Cpu| cpu.poke(TWCR, 0);
    let reset = |cpu: &mut Cpu| test_hooks::reset_cpu(cpu, ResetKind::Watchdog);
    for clocks in [1, 4] {
        for op in [cut_in_a_read(clocks, off), cut_in_a_read(clocks, reset)] {
            let I2cOp::Cut {
                clocks: had,
                bits: _,
                sda: true,
                low: true,
                fell,
                ..
            } = op
            else {
                panic!("{op:?}");
            };
            let told = u64::from(had) - u64::from(fell.is_none());
            assert_eq!(told, clocks, "{op:?}");
        }
    }
}

/// A target loses its supply at each cycle of the byte it sends, 0x5A, and lets go of `SDA`. The
/// bits left read as ones, and with `SCL` high its low ends as a STOP inside the byte.
#[test]
fn a_target_that_loses_its_supply_in_a_byte_ends_it_as_on_the_edges() {
    let start = |cpu: &mut Cpu, run: &mut dyn FnMut(&mut Cpu, u64)| {
        for (twdr, flags, cycles) in [(0, TWSTA, 2 * T), ((8 << 1) | 1, 0, 10 * T), (0, 0, 0)] {
            cpu.poke(TWDR, twdr);
            let at = cpu.cycles();
            cpu.poke(TWCR, TWEN | TWINT | flags);
            run(cpu, at + cycles);
        }
    };
    let notes = |cpu: &mut Cpu| {
        std::iter::from_fn(|| cpu.take_i2c())
            .map(|stamp| (stamp.at, stamp.note))
            .collect::<Vec<_>>()
    };
    let mut errors = 0;
    for lost in 1..9 * T {
        let mut edges = machine();
        let mut peer = Peer::at(&mut edges, 8);
        peer.reads.push_back(0x5A);
        start(&mut edges, &mut |cpu, cycle| peer.run(cpu, cycle));
        let from = edges.cycles();
        peer.run(&mut edges, from + lost);
        peer.lose_supply(&mut edges);
        peer.run(&mut edges, from + 11 * T);

        let mut records = machine();
        records.hold_i2c(Some(HOLD));
        let mut idle = Peer::new(&mut records);
        let mut target = Target {
            ops: Vec::new(),
            edges: Vec::new(),
            reads: vec![0x5A],
            addressed: false,
        };
        start(&mut records, &mut |cpu, cycle| {
            target.run(cpu, &mut idle, cycle)
        });
        target.run(&mut records, &mut idle, from + lost);
        if test_hooks::lose_i2c_target(&mut records, 8) {
            idle.drive(&mut records, Line::Sda, true);
            idle.drive(&mut records, Line::Sda, false);
        }
        target.run(&mut records, &mut idle, from + 11 * T);
        let on_edges = notes(&mut edges);
        assert_eq!(notes(&mut records), on_edges, "lost at {lost}");
        errors += usize::from(on_edges.iter().any(|(_, note)| *note == I2cNote::BusError));
    }
    assert!(errors > 0);
}
