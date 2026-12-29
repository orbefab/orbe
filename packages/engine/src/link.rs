//! The records active chips sent each other in a transient run.
//!
//! ```text
//! traces/link.csv   when a chip in the netlist can send records of its own
//!   t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes
//!   <end ps>,<start ps>,<sender part name>,<sender pin>,<spi, pulses, duty or i2c>,<cs>,<phases>,<bytes>,<hash>,<lanes>
//! ```
//!
//! A `spi` row's `cs` is `held` or `released`, its `phases` are its phases before the data,
//! each `<bits>/<lanes>:<value in hex>`, separated by spaces, its `bytes` and `hash` are the
//! data's length and the first 16 hex digits of the data's SHA-256, and its `lanes` are the
//! data's lanes. A `pulses` row's `phases` is `idle=0` or `idle=1`, and its `bytes` and `hash`
//! cover each pulse as its level byte, then its duration in picoseconds as a little-endian
//! `u64`. A `duty` row's `phases` is `<duty>/<steps>@<hz>`. An `i2c` row's `phases` are its bus
//! events in order, separated by spaces, as `S` a START, `W<byte in hex>` a byte the master wrote,
//! `R` a byte it reads, `A` or `N` its ACK or NACK after that byte, and `P` a STOP. The targets'
//! answer follows the record's last event: `+` or `-` after a written byte for their ACK or
//! NACK, and the byte in hex after `R`. Every other cell is empty.

use orbe_model::{Cs, Duty, Pulses, Spi, SpiPhase, Time};

use crate::netlist::NetId;

use sha2::{Digest, Sha256};
use std::fmt::Write;

use crate::name::Name;

/// One record a chip's core made. `end` is a stop of its sender, where every chip whose record
/// pins sit on its nets takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// How many records its sender made before it.
    pub seq: u64,
    pub start: Time,
    pub end: Time,
    /// The peripheral that sent the record, such as `RMT`, `SPI2` or `LEDC`.
    pub peripheral: &'static str,
    /// The sender's pin that names the link.
    pub pin: &'static str,
    pub kind: RecordKind,
}

/// What a record holds, and the nets of the sender's pins when it sent. A receiver whose own
/// record pins sit on those nets takes it.
#[derive(Clone, Debug, PartialEq)]
pub enum RecordKind {
    /// `bang` says what a record of bits firmware shifted out by toggling port pins holds of
    /// its clock's edges, and is `None` for an SPI peripheral's.
    Spi {
        spi: Spi,
        nets: SpiNets,
        pins: SpiPinNames,
        bang: Option<orbe_mcu::BangClock>,
    },
    Pulses {
        pulses: Pulses,
        net: NetId,
    },
    /// `duty` is `None` when the sender's pin stopped carrying the PWM and is a plain level
    /// again.
    Duty {
        duty: Option<Duty>,
        net: NetId,
    },
    /// An I2C master's bus events on its `SCL` and `SDA` nets. A target whose own `SCL` and
    /// `SDA` sit on those nets takes it.
    /// `sda_pin` names the sender's pin on `sda`. `answer` is what the targets answered the
    /// record's last event with, the wired-AND of their ACKs, low in bit 0, or of the bytes
    /// they read out, once the run has it. `None` on a record that reads nothing.
    I2c {
        i2c: orbe_mcu::I2cSent,
        scl: NetId,
        sda: NetId,
        sda_pin: &'static str,
        answer: Option<u8>,
    },
}

impl RecordKind {
    /// Each net whose pins hold still while the record passes. A `Duty` record's pin makes the
    /// PWM's edges too, so it names none.
    pub(crate) fn still(&self) -> impl Iterator<Item = NetId> {
        let nets = match self {
            RecordKind::Spi { nets, .. } => {
                let [d0, d1, d2, d3] = nets.data;
                [nets.cs, nets.sclk, d0, d1, d2, d3]
            }
            RecordKind::Pulses { net, .. } => [Some(*net), None, None, None, None, None],
            RecordKind::I2c { scl, sda, .. } => [Some(*scl), Some(*sda), None, None, None, None],
            RecordKind::Duty { .. } => [None; 6],
        };
        nets.into_iter().flatten()
    }
}

/// The nets of an SPI host's CS, SCLK and data pins. A receiver takes the transaction when its
/// own CS and SCLK pins sit on `cs` and `sclk`. `None` for a signal the host has no pin with a
/// net for, which no receiver takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiNets {
    pub cs: Option<NetId>,
    pub sclk: Option<NetId>,
    /// D0 to D3. `None` for a lane the host has no pin for.
    pub data: [Option<NetId>; 4],
}

/// The sender pin names corresponding to [`SpiNets`], for diagnostics naming an SPI pin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpiPinNames {
    pub cs: Option<&'static str>,
    pub sclk: Option<&'static str>,
    /// D0 to D3.
    pub data: [Option<&'static str>; 4],
}

/// Why [`Link::csv`] cannot write a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// `duty.resolution` is 32 or more.
    Resolution,
}

/// One delivered record and which sender of the run made it. `sender` indexes the run's
/// senders, chips in part order.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkRow {
    pub sender: u16,
    pub record: Record,
}

/// What the targets answered on MISO at one landing: one entry for each SPI record that reads,
/// from a sender stopped there. Each byte starts at `0xFF`, which a line no target drives reads.
/// A bit reads low where any target that answers drives it low.
#[derive(Debug, Default)]
pub(crate) struct Answers(Vec<Answer>);

#[derive(Debug)]
pub(crate) struct Answer {
    /// The sender's slot among the run's cores.
    pub(crate) slot: usize,
    pub(crate) sender: u16,
    pub(crate) seq: u64,
    pub(crate) miso: Vec<u8>,
}

impl Answers {
    /// An answer of `reads` bytes for `sender`'s record `seq`, which no target has driven yet.
    pub(crate) fn open(&mut self, slot: usize, sender: u16, seq: u64, reads: usize) {
        self.0.push(Answer {
            slot,
            sender,
            seq,
            miso: vec![0xff; reads],
        });
    }

    /// The answer opened last sits on a line a part holds low.
    pub(crate) fn hold_low(&mut self) {
        let answer = self.0.last_mut().expect("an answer is open");
        answer.miso.fill(0);
    }

    /// A target drives `byte` as byte `index` of the answer to `row`'s record.
    pub(crate) fn drive(&mut self, row: &LinkRow, index: usize, byte: u8) {
        let answer = self
            .0
            .iter_mut()
            .find(|answer| answer.sender == row.sender && answer.seq == row.record.seq)
            .expect("a record that reads has an open answer");
        answer.miso[index] &= byte;
    }

    pub(crate) fn into_vec(self) -> Vec<Answer> {
        self.0
    }
}

/// A run's senders, each as its part's name, and the records they sent, ordered by end, then
/// by sender name, then by sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    senders: Vec<Name>,
    rows: Vec<LinkRow>,
}

impl Link {
    pub fn new(senders: Vec<Name>, rows: Vec<LinkRow>) -> Link {
        Link { senders, rows }
    }

    /// The bytes of `link.csv`. The header, then one row per record in order, each line ended
    /// by `\n`. A duty whose resolution is 32 or more is [`LinkError::Resolution`].
    pub fn csv(&self) -> Result<Vec<u8>, LinkError> {
        let mut text = String::from("t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n");
        for row in &self.rows {
            let record = &row.record;
            let part = self.senders[usize::from(row.sender)].as_str();
            write!(
                text,
                "{},{},{part},{},",
                record.end.as_ps(),
                record.start.as_ps(),
                record.pin
            )
            .expect("a String takes every write");
            match &record.kind {
                RecordKind::Spi { spi, .. } => {
                    let cs = match spi.cs {
                        Cs::Held => "held",
                        Cs::Released => "released",
                    };
                    let phases: Vec<String> = spi.phases.iter().map(phase).collect();
                    writeln!(
                        text,
                        "spi,{cs},{},{},{},{}",
                        phases.join(" "),
                        spi.data.len(),
                        hash(&spi.data),
                        spi.lanes.count()
                    )
                }
                RecordKind::Pulses { pulses, .. } => {
                    let payload: Vec<u8> = pulses
                        .pulses
                        .iter()
                        .flat_map(|&(level, ps)| {
                            std::iter::once(u8::from(level)).chain(ps.to_le_bytes())
                        })
                        .collect();
                    writeln!(
                        text,
                        "pulses,,idle={},{},{},",
                        u8::from(pulses.idle),
                        payload.len(),
                        hash(&payload)
                    )
                }
                RecordKind::Duty {
                    duty: Some(duty), ..
                } => writeln!(
                    text,
                    "duty,,{}/{}@{},,,",
                    duty.duty,
                    duty_steps(duty.resolution)?,
                    duty.hz
                ),
                RecordKind::Duty { duty: None, .. } => writeln!(text, "duty,,released,,,"),
                RecordKind::I2c {
                    i2c,
                    sda_pin,
                    answer,
                    ..
                } => {
                    let last = i2c.ops.len().saturating_sub(1);
                    let ops: Vec<String> = (i2c.ops.iter().enumerate())
                        .map(|(k, op)| {
                            let answer = answer.filter(|_| k == last);
                            match (op, answer) {
                                (orbe_mcu::I2cOp::Start, _) => "S".to_string(),
                                (orbe_mcu::I2cOp::Write(b), None) => format!("W{b:02x}"),
                                (orbe_mcu::I2cOp::Write(b), Some(ack)) => {
                                    let sign = if ack & 1 == 0 { '+' } else { '-' };
                                    format!("W{b:02x}{sign}")
                                }
                                (orbe_mcu::I2cOp::Read, None) => "R".to_string(),
                                (orbe_mcu::I2cOp::Read, Some(byte)) => format!("R{byte:02x}"),
                                (orbe_mcu::I2cOp::MasterAck(true), _) => "A".to_string(),
                                (orbe_mcu::I2cOp::MasterAck(false), _) => "N".to_string(),
                                (orbe_mcu::I2cOp::Stop, _) => "P".to_string(),
                                (
                                    orbe_mcu::I2cOp::ToPins { .. } | orbe_mcu::I2cOp::Cut { .. },
                                    _,
                                ) => "pins".to_string(),
                            }
                        })
                        .collect();
                    writeln!(text, "i2c,,{},,,{sda_pin}", ops.join(" "))
                }
            }
            .expect("a String takes every write");
        }
        Ok(text.into_bytes())
    }
}

/// `2^resolution` when `resolution` is below 32.
fn duty_steps(resolution: u8) -> Result<u64, LinkError> {
    1u64.checked_shl(u32::from(resolution))
        .filter(|_| resolution < 32)
        .ok_or(LinkError::Resolution)
}

/// `<bits>/<lanes>:<value>`, the value in lowercase hex with one digit per four bits or part.
fn phase(phase: &SpiPhase) -> String {
    let digits = usize::from(phase.bits.div_ceil(4));
    format!(
        "{}/{}:{:0digits$x}",
        phase.bits,
        phase.lanes.count(),
        phase.value
    )
}

/// The first 16 hex digits of the SHA-256 of `bytes`.
pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbe_model::{Lanes, Miso};

    fn spi(seq: u64, end: u64, cs: Cs, data: &[u8]) -> Record {
        Record {
            seq,
            start: Time::from_ps(end - 100),
            end: Time::from_ps(end),
            peripheral: "SPI2",
            pin: "CS",
            kind: RecordKind::Spi {
                spi: Spi {
                    phases: vec![
                        SpiPhase {
                            bits: 8,
                            lanes: Lanes::One,
                            value: 0x02,
                        },
                        SpiPhase {
                            bits: 24,
                            lanes: Lanes::One,
                            value: 0x2c00,
                        },
                    ],
                    lanes: Lanes::Four,
                    data: data.into(),
                    clock_hz: 40_000_000,
                    cs,
                    miso: Miso::None,
                },
                nets: SpiNets {
                    cs: Some(NetId::GROUND),
                    sclk: Some(NetId::GROUND),
                    data: [Some(NetId::GROUND), None, None, None],
                },
                pins: SpiPinNames::default(),
                bang: None,
            },
        }
    }

    /// An undriven byte reads `0xFF`, and two targets that answer one byte pull low each bit
    /// either drives low.
    #[test]
    fn an_answer_starts_at_0xff_and_ands_what_targets_drive() {
        let row = LinkRow {
            sender: 1,
            record: spi(4, 500, Cs::Released, b""),
        };
        let mut answers = Answers::default();
        answers.open(0, 0, 4, 1);
        answers.open(2, 1, 4, 3);
        answers.drive(&row, 0, 0xf0);
        answers.drive(&row, 0, 0x3c);
        answers.drive(&row, 2, 0x5a);
        let answers = answers.into_vec();
        assert_eq!(answers[0].miso, [0xff]);
        assert_eq!(
            (answers[1].slot, &answers[1].miso[..]),
            (2, &[0x30, 0xff, 0x5a][..])
        );
    }

    #[test]
    fn each_kind_writes_its_row() {
        let names = vec![Name::new("rp1").unwrap(), Name::new("u2").unwrap()];
        let rows = vec![
            LinkRow {
                sender: 0,
                record: spi(0, 500, Cs::Held, b"abc"),
            },
            LinkRow {
                sender: 1,
                record: Record {
                    seq: 0,
                    start: Time::from_ps(600),
                    end: Time::from_ps(900),
                    peripheral: "RMT",
                    pin: "GPIO0",
                    kind: RecordKind::Pulses {
                        pulses: Pulses {
                            idle: false,
                            pulses: vec![(true, 400), (false, 850)].into(),
                        },
                        net: NetId::GROUND,
                    },
                },
            },
            LinkRow {
                sender: 1,
                record: Record {
                    seq: 1,
                    start: Time::from_ps(1000),
                    end: Time::from_ps(1000),
                    peripheral: "LEDC",
                    pin: "GPIO21",
                    kind: RecordKind::Duty {
                        duty: Some(Duty {
                            duty: 512,
                            resolution: 10,
                            hz: 5000,
                        }),
                        net: NetId::GROUND,
                    },
                },
            },
            LinkRow {
                sender: 1,
                record: Record {
                    seq: 2,
                    start: Time::from_ps(1100),
                    end: Time::from_ps(1100),
                    peripheral: "LEDC",
                    pin: "GPIO21",
                    kind: RecordKind::Duty {
                        duty: None,
                        net: NetId::GROUND,
                    },
                },
            },
        ];
        let pulses = [1, 144, 1, 0, 0, 0, 0, 0, 0, 0, 82, 3, 0, 0, 0, 0, 0, 0];
        let csv = String::from_utf8(Link::new(names, rows).csv().unwrap()).unwrap();
        assert_eq!(
            csv,
            format!(
                "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes\n\
                 500,400,rp1,CS,spi,held,8/1:02 24/1:002c00,3,{},4\n\
                 900,600,u2,GPIO0,pulses,,idle=0,18,{},\n\
                 1000,1000,u2,GPIO21,duty,,512/1024@5000,,,\n\
                 1100,1100,u2,GPIO21,duty,,released,,,\n",
                hash(b"abc"),
                hash(&pulses),
            )
        );
    }

    fn duty(resolution: u8) -> Link {
        Link::new(
            vec![Name::new("u1").unwrap()],
            vec![LinkRow {
                sender: 0,
                record: Record {
                    seq: 0,
                    start: Time::from_ps(0),
                    end: Time::from_ps(1),
                    peripheral: "LEDC",
                    pin: "GPIO21",
                    kind: RecordKind::Duty {
                        duty: Some(Duty {
                            duty: 1,
                            resolution,
                            hz: 1,
                        }),
                        net: NetId::GROUND,
                    },
                },
            }],
        )
    }

    #[test]
    fn a_duty_resolution_of_32_or_more_is_an_error() {
        assert_eq!(duty(32).csv(), Err(LinkError::Resolution));
        assert_eq!(duty(64).csv(), Err(LinkError::Resolution));
        let csv = String::from_utf8(duty(31).csv().unwrap()).unwrap();
        assert!(csv.contains("1/2147483648@1"), "{csv}");
    }
}
