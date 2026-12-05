//! GDMA, the DMA controller of five channel pairs.
//!
//! OUT channels read their descriptor lists from data-bus SRAM for SPI2 (0), SPI3 (1), AES (6)
//! and SHA (7). IN channels write peripheral output into data-bus SRAM for AES (6), updating each
//! consumed descriptor in SRAM (`owner = 0`, `length`, `suc_eof`) and
//! `GDMA_IN_SUC_EOF_DES_ADDR_CHn_REG`. An IN link may name a descriptor in SRAM for SPI2 or SPI3
//! too, which refuse every transfer that would fill it.
//!
//! A descriptor is three words: `size` in bits 0 to 11, `length` in bits 12 to 23, `suc_eof` in
//! bit 30 and `owner` in bit 31, then the buffer's address, then the next descriptor's. An OUT
//! channel sends `length` bytes of each buffer in turn, through the one with `suc_eof`.
//! `GDMA_{IN,OUT}LINK_ADDR` holds the low 20 bits of the first descriptor's address in the
//! data-bus SRAM window (`0x3fc8_8000..0x3fd0_0000`). The model reads the whole OUT list when the
//! transfer starts, and the CPU cannot change a byte of it while SPI2 or SPI3 sends from it, as
//! `Soc::in_flight` says.
//!
//! An OUT buffer may also lie in external RAM, the data bus's `0x3c00_0000..0x3e00_0000`, which
//! GDMA reaches through its second AHB bus and the MMU, not through the data cache (ESP32-S3 TRM
//! v1.8 §3.3, §3.4.9 and §4.3.4). The descriptors stay in internal RAM, as §3.3 says the linked
//! lists are. The caller reads such a buffer. Its block size, `GDMA_OUT_EXT_MEM_BK_SIZE_CHn`,
//! sets only the burst length on the bus, since an OUT descriptor needs no alignment (Table
//! 3.4-3), so the bytes sent do not depend on it; its reserved value 3 ends the run.
//!
//! An IN link started at a non-SRAM address (such as address 0, which IDF's shared crypto DMA
//! writes to the AES IN channel beside each SHA hash) parks without starting. Starting an OUT
//! link or an SRAM IN link for an unmodeled peripheral, or changing a channel's `peri_sel` while
//! its link is started, ends the run.
//!
//! Each channel pair raises its IN interrupt (`ETS_DMA_IN_CHn_INTR_SOURCE`, 66..=70) on `IN_DONE`
//! / `IN_SUC_EOF` and its OUT interrupt (`ETS_DMA_OUT_CHn_INTR_SOURCE`, 71..=75) on `OUT_DONE` /
//! `OUT_EOF` / `OUT_TOTAL_EOF`. Registers come from IDF's
//! `soc/esp32s3/register/soc/gdma_reg.h` and `gdma_struct.h`.

use std::ops::Range;

use super::aes;
use super::clock::Tick;
use super::sha;
use super::spi2::Setting;

pub(crate) const CHANNELS: usize = 5;
/// The words of one channel pair, `GDMA_IN_CONF0_CHn_REG` to `GDMA_OUT_PERI_SEL_CHn_REG`.
const WORDS: usize = 0xc0 / 4;

const IN_CONF0: u32 = 0x00;
const IN_CONF1: u32 = 0x04;
const IN_INT_RAW: u32 = 0x08;
const IN_INT_ST: u32 = 0x0c;
const IN_INT_ENA: u32 = 0x10;
const IN_INT_CLR: u32 = 0x14;
const IN_LINK: u32 = 0x20;
const IN_SUC_EOF_DES_ADDR: u32 = 0x28;
const IN_DSCR: u32 = 0x30;
const IN_WEIGHT: u32 = 0x3c;
const IN_PRI: u32 = 0x44;
const IN_PERI_SEL: u32 = 0x48;
/// The OUT registers sit this far above their IN twins.
const OUT: u32 = 0x60;

const RST: u32 = 1 << 0;
/// `GDMA_OUT_AUTO_WRBACK`, which writes each OUT descriptor back once its buffer is sent.
pub(crate) const AUTO_WRBACK: u32 = 1 << 2;
/// `GDMA_MEM_TRANS_EN`, which copies memory to memory.
pub(crate) const MEM_TRANS_EN: u32 = 1 << 4;
/// `GDMA_{IN,OUT}_CHECK_OWNER`.
const CHECK_OWNER: u32 = 1 << 12;
/// `GDMA_OUT_EXT_MEM_BK_SIZE_CHn`, the block size of a burst from external RAM: 16, 32 or 64
/// bytes, and 3 reserved (TRM v1.8 Register 3.6).
const OUT_EXT_MEM_BK_SIZE_SHIFT: u32 = 13;
const EXT_MEM_BK_SIZE_RESERVED: u32 = 3;
/// `GDMA_OUTLINK_ADDR`, `GDMA_OUTLINK_STOP`, `GDMA_OUTLINK_START`, `GDMA_OUTLINK_RESTART` and
/// `GDMA_OUTLINK_PARK`.
const OUTLINK_ADDR: u32 = 0xf_ffff;
const OUTLINK_STOP: u32 = 1 << 20;
const OUTLINK_START: u32 = 1 << 21;
pub(crate) const OUTLINK_RESTART: u32 = 1 << 22;
const OUTLINK_PARK: u32 = 1 << 23;
/// The IN link's stop, start, restart and park bits, one above the OUT link's.
const INLINK_STROBES: u32 = 0x7 << 21;
const INLINK_STOP: u32 = 1 << 21;
const INLINK_START: u32 = 1 << 22;
pub(crate) const INLINK_RESTART: u32 = 1 << 23;
const INLINK_PARK: u32 = 1 << 24;

/// GDMA IN interrupt bits.
const IN_DONE: u32 = 1 << 0;
const IN_SUC_EOF: u32 = 1 << 1;
/// `IN_ERR_EOF` (UHCI0 only; IDF enables it alongside `IN_SUC_EOF` on `on_recv_eof`).
const IN_ERR_EOF: u32 = 1 << 2;
/// Allowed bits of `GDMA_IN_INT_ENA_CHn_REG`.
pub(crate) const IN_INT_ENA_ALLOWED: u32 = IN_DONE | IN_SUC_EOF | IN_ERR_EOF;

/// GDMA OUT interrupt bits.
const OUT_DONE: u32 = 1 << 0;
const OUT_EOF: u32 = 1 << 1;
const OUT_TOTAL_EOF: u32 = 1 << 3;
/// Allowed bits of `GDMA_OUT_INT_ENA_CHn_REG`.
pub(crate) const OUT_INT_ENA_ALLOWED: u32 = OUT_DONE | OUT_EOF | OUT_TOTAL_EOF;

/// Interrupt matrix sources: `ETS_DMA_IN_CH0_INTR_SOURCE`..=CH4 and
/// `ETS_DMA_OUT_CH0_INTR_SOURCE`..=CH4.
pub(crate) const IN_SOURCE0: u32 = 66;
pub(crate) const OUT_SOURCE0: u32 = 71;

/// `GDMA_PERI_{IN,OUT}_SEL`'s values for SPI2 and SPI3 (`SOC_GDMA_TRIG_PERIPH_SPI2`,
/// `..._SPI3`).
pub(crate) const SPI2: u32 = 0;
pub(crate) const SPI3: u32 = 1;

/// The data-bus SRAM window, where a descriptor and its buffer lie.
pub(crate) const DMA_RAM: Range<u32> = 0x3fc8_8000..0x3fd0_0000;
/// The data-bus window of external RAM that GDMA reaches through the MMU (TRM v1.8 §3.4.9 and
/// §4.3.4), where an OUT buffer may lie.
pub(crate) const EXT_RAM: Range<u32> = 0x3c00_0000..0x3e00_0000;
/// The high bits `GDMA_{IN,OUT}LINK_ADDR` leaves out.
const LINK_BASE: u32 = 0x3fc0_0000;

/// The descriptors the data-bus SRAM holds apart, so a list longer than this goes round a loop.
const MOST_DESCRIPTORS: u32 = (DMA_RAM.end - DMA_RAM.start) / 12;
const SUC_EOF: u32 = 1 << 30;
const OWNER: u32 = 1 << 31;

/// A channel pair's registers at reset, by offset over 4.
const RESET: [(u32, u32); 8] = [
    (IN_CONF1, 0xc),
    (IN_LINK, 0x0110_0000),
    (IN_WEIGHT, 0xf00),
    (IN_PERI_SEL, 0x3f),
    (OUT, 0x8),
    (OUT + IN_LINK, OUTLINK_PARK),
    (OUT + IN_WEIGHT, 0xf00),
    (OUT + IN_PERI_SEL, 0x3f),
];

/// The EDMA permission registers of SENSITIVE, from IDF's `soc/esp32s3/register/soc/
/// sensitive_reg.h`: the three boundaries, at these offsets with these resets, and each
/// peripheral's attribute word, which resets to `0xf`.
pub(crate) const EDMA_BOUNDARIES: [(u32, u32); 3] = [(0x2ac, 0), (0x2b0, 0x2000), (0x2b4, 0x2000)];
pub(crate) const EDMA_ATTR_RESET: u32 = 0xf;

/// The offset in SENSITIVE of `SENSITIVE_EDMA_PMS_<peripheral>_REG` for a GDMA peripheral the
/// model feeds.
pub(crate) fn edma_attr(peripheral: u32) -> Option<u32> {
    Some(match peripheral {
        SPI2 => 0x2bc,
        SPI3 => 0x2c4,
        aes::PERIPHERAL => 0x2ec,
        sha::PERIPHERAL => 0x2f4,
        _ => return None,
    })
}

/// What the EDMA permission registers let one peripheral read in external RAM (ESP32-S3 TRM
/// v1.8 §3.4.10 and §15.5.3). The three boundaries, in 4 KB units above `0x3c00_0000`, split
/// the window into four areas. No peripheral reaches area 0, below boundary 0, or area 3, from
/// boundary 2 on. Bit 0 of the attribute grants reads in area 1, from boundary 0 to boundary 1,
/// and bit 2 in area 2, from boundary 1 to boundary 2. At reset area 1 is the whole window and
/// every peripheral may read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edma {
    pub(crate) boundaries: [u32; 3],
    pub(crate) attr: u32,
}

impl Edma {
    /// Whether the peripheral may read every byte of the `len` bytes at `addr`.
    pub(crate) fn reads(self, addr: u32, len: u32) -> bool {
        let edge =
            |k: usize| u64::from(EXT_RAM.start) + u64::from(self.boundaries[k] & 0x3fff) * 0x1000;
        let end = u64::from(addr) + u64::from(len);
        let mut at = u64::from(addr);
        for (area, bit) in [(edge(0)..edge(1), 0), (edge(1)..edge(2), 2)] {
            if self.attr >> bit & 1 != 0 && area.contains(&at) {
                at = area.end.min(end);
            }
        }
        at >= end
    }
}

/// A validated GDMA IN writeback plan prepared when a peripheral starts and committed when it
/// completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReceivePlan {
    pub(crate) channel: usize,
    pub(crate) eof_desc: u32,
    /// `(buffer_addr, byte_len)` slices to fill in order from the peripheral's output.
    pub(crate) buffers: Vec<(u32, usize)>,
    /// `(descriptor_addr, new_dw0)` descriptor writebacks (`owner = 0`, `length`, `suc_eof`).
    pub(crate) writebacks: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Gdma {
    regs: [[u32; WORDS]; CHANNELS],
    /// The descriptor each OUT channel's link started at, until a transfer takes it, or a stop
    /// or a channel reset drops it.
    started: [Option<u32>; CHANNELS],
    /// The tick each OUT channel's link last started, from which it fills its FIFO.
    linked: [Tick; CHANNELS],
    /// The descriptor each IN channel's link started at in SRAM, until a transfer completes, or a
    /// stop or a channel reset drops it.
    in_started: [Option<u32>; CHANNELS],
}

impl Gdma {
    pub(crate) fn new() -> Gdma {
        let mut pair = [0; WORDS];
        for (offset, value) in RESET {
            pair[(offset / 4) as usize] = value;
        }
        Gdma {
            regs: [pair; CHANNELS],
            started: [None; CHANNELS],
            linked: [Tick(0); CHANNELS],
            in_started: [None; CHANNELS],
        }
    }

    /// Notes that a write of `value` at `offset`, which [`Self::write`] took, landed at `now`.
    pub(crate) fn wrote_at(&mut self, offset: u32, value: u32, now: Tick) {
        if let Some((channel, at)) = Self::kept(offset)
            && at == OUT + IN_LINK
            && value & OUTLINK_START != 0
        {
            self.linked[channel] = now;
        }
    }

    /// The tick the unique OUT channel started for `peripheral` started its link, and the bytes
    /// of each burst it reads from external RAM, `GDMA_OUT_EXT_MEM_BK_SIZE_CHn`'s 16, 32 or 64
    /// (TRM v1.8 Table 3.4-4).
    pub(crate) fn out_link(&self, peripheral: u32) -> Option<(Tick, u32)> {
        let mut feeding = (0..CHANNELS).filter(|&channel| {
            self.started[channel].is_some()
                && self.regs[channel][((OUT + IN_PERI_SEL) / 4) as usize] & 0x3f == peripheral
        });
        let (Some(channel), None) = (feeding.next(), feeding.next()) else {
            return None;
        };
        let conf1 = self.regs[channel][((OUT + IN_CONF1) / 4) as usize];
        let block = 16 << ((conf1 >> OUT_EXT_MEM_BK_SIZE_SHIFT) & 0x3).min(2);
        Some((self.linked[channel], block))
    }

    /// Interrupt source bitmask for GDMA IN CH0..CH4 and OUT CH0..CH4.
    pub(crate) fn interrupt_sources(&self) -> u128 {
        let mut mask = 0u128;
        for ch in 0..CHANNELS {
            let regs = &self.regs[ch];
            let in_st = regs[(IN_INT_RAW / 4) as usize] & regs[(IN_INT_ENA / 4) as usize];
            if in_st != 0 {
                mask |= 1u128 << (IN_SOURCE0 + ch as u32);
            }
            let out_st =
                regs[((OUT + IN_INT_RAW) / 4) as usize] & regs[((OUT + IN_INT_ENA) / 4) as usize];
            if out_st != 0 {
                mask |= 1u128 << (OUT_SOURCE0 + ch as u32);
            }
        }
        mask
    }

    /// The channel and the offset in its pair of a kept register at `offset`.
    fn kept(offset: u32) -> Option<(usize, u32)> {
        let channel = (offset / 0xc0) as usize;
        let at = offset % 0xc0;
        let local = at % OUT;
        let kept = matches!(
            local,
            IN_CONF0
                ..=IN_INT_CLR
                    | IN_LINK
                    | IN_SUC_EOF_DES_ADDR
                    | IN_DSCR
                    | IN_WEIGHT
                    | IN_PRI
                    | IN_PERI_SEL
        );
        (channel < CHANNELS && kept).then_some((channel, at))
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        let (channel, at) = Self::kept(offset)?;
        let regs = &self.regs[channel];
        let word = |at: u32| regs[(at / 4) as usize];
        Some(match at % OUT {
            IN_INT_ST => word(at - IN_INT_ST + IN_INT_RAW) & word(at - IN_INT_ST + IN_INT_ENA),
            IN_INT_CLR => 0,
            IN_LINK if at >= OUT => {
                let park = if self.started[channel].is_some() {
                    0
                } else {
                    OUTLINK_PARK
                };
                word(at) & OUTLINK_ADDR | park
            }
            IN_LINK => {
                let park = if self.in_started[channel].is_some() {
                    0
                } else {
                    INLINK_PARK
                };
                (word(at) & !(INLINK_STROBES | INLINK_PARK)) | park
            }
            _ => word(at),
        })
    }

    /// Writes the register at `offset`, and returns whether the model keeps it, or the setting
    /// that refuses the write, which then leaves every register as it was.
    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Result<bool, &'static str> {
        let Some((channel, at)) = Self::kept(offset) else {
            return Ok(false);
        };
        let out = at >= OUT;
        let base = if out { OUT } else { 0 };
        let peri_sel = self.regs[channel][((base + IN_PERI_SEL) / 4) as usize] & 0x3f;
        let listed = DMA_RAM.contains(&(LINK_BASE | value & OUTLINK_ADDR));
        let (start, fed, started): (u32, &[u32], bool) = if out {
            let fed = &[SPI2, SPI3, aes::PERIPHERAL, sha::PERIPHERAL];
            (OUTLINK_START, fed, self.started[channel].is_some())
        } else {
            let fed = &[SPI2, SPI3, aes::PERIPHERAL];
            (INLINK_START, fed, self.in_started[channel].is_some())
        };
        let refused = if at == base + IN_LINK
            && value & start != 0
            && (out || listed)
            && !fed.contains(&peri_sel)
        {
            Some("link_peripheral")
        } else if at == base + IN_PERI_SEL && started && value & 0x3f != peri_sel {
            Some("peri_sel_while_started")
        } else {
            None
        };
        if let Some(setting) = refused {
            return Err(setting);
        }
        let word = &mut self.regs[channel][(at / 4) as usize];
        match at % OUT {
            IN_CONF0 => {
                *word = value;
                if value & RST != 0 {
                    if out {
                        self.started[channel] = None;
                    } else {
                        self.in_started[channel] = None;
                    }
                }
            }
            IN_INT_RAW | IN_INT_ST | IN_SUC_EOF_DES_ADDR | IN_DSCR => {}
            IN_INT_CLR => {
                self.regs[channel][((at - IN_INT_CLR + IN_INT_RAW) / 4) as usize] &= !value
            }
            IN_LINK if out => {
                *word = value & OUTLINK_ADDR;
                if value & OUTLINK_STOP != 0 {
                    self.started[channel] = None;
                }
                if value & OUTLINK_START != 0 {
                    self.started[channel] = Some(LINK_BASE | value & OUTLINK_ADDR);
                }
            }
            IN_LINK => {
                *word = value & !(INLINK_STROBES | INLINK_PARK);
                if value & INLINK_STOP != 0 {
                    self.in_started[channel] = None;
                }
                if value & INLINK_START != 0 {
                    self.in_started[channel] = listed.then_some(LINK_BASE | value & OUTLINK_ADDR);
                }
            }
            _ => *word = value,
        }
        Ok(true)
    }

    /// Reads `bytes` bytes from the unique OUT channel started for `peripheral` and immediately
    /// latches its OUT completion interrupts. Used for synchronous OUT consumers (SPI2, SPI3,
    /// SHA).
    pub(crate) fn send(
        &mut self,
        peripheral: u32,
        bytes: usize,
        byte: impl FnMut(u32) -> u8,
        external: impl FnMut(u32, u32, &mut Vec<u8>) -> Result<(), Setting>,
    ) -> Result<Vec<u8>, Setting> {
        let (channel, data) = self.read_out_list(peripheral, bytes, byte, external)?;
        self.finish_send(channel);
        Ok(data)
    }

    /// Reads `bytes` bytes from the unique OUT channel started for `peripheral` without yet
    /// latching its OUT interrupts, returning `(channel, data)` so an asynchronous peripheral
    /// (such as AES DMA) can latch completion when it finishes. `byte` reads the data-bus SRAM,
    /// and `external(addr, len, data)` appends the `len` bytes of a buffer at `addr` in
    /// [`EXT_RAM`] to `data`, or refuses them.
    pub(crate) fn read_out_list(
        &mut self,
        peripheral: u32,
        bytes: usize,
        mut byte: impl FnMut(u32) -> u8,
        mut external: impl FnMut(u32, u32, &mut Vec<u8>) -> Result<(), Setting>,
    ) -> Result<(usize, Vec<u8>), Setting> {
        let mut feeding = (0..CHANNELS).filter(|&channel| {
            self.started[channel].is_some()
                && self.regs[channel][((OUT + IN_PERI_SEL) / 4) as usize] & 0x3f == peripheral
        });
        let (Some(channel), None) = (feeding.next(), feeding.next()) else {
            return Err(Setting::DmaLink);
        };
        let conf1 = self.regs[channel][((OUT + IN_CONF1) / 4) as usize];
        let check_owner = conf1 & CHECK_OWNER != 0;
        let block_size = (conf1 >> OUT_EXT_MEM_BK_SIZE_SHIFT) & 0x3;
        let mut at = self.started[channel].expect("started");
        let mut data = Vec::with_capacity(bytes);
        for _ in 0..=MOST_DESCRIPTORS {
            if !at.is_multiple_of(4) || !inside_sram(at, 12) {
                return Err(Setting::DmaDescriptor);
            }
            let [head, buffer, next] = [at, at + 4, at + 8]
                .map(|word| u32::from_le_bytes([0, 1, 2, 3].map(|k| byte(word + k))));
            let length = (head >> 12) & 0xfff;
            if check_owner && head & OWNER == 0 {
                return Err(Setting::DmaDescriptor);
            }
            if length == 0 {
            } else if inside_sram(buffer, length) {
                data.extend((buffer..buffer + length).map(&mut byte));
            } else if inside(&EXT_RAM, buffer, length) {
                if block_size == EXT_MEM_BK_SIZE_RESERVED {
                    return Err(Setting::DmaBlockSize);
                }
                external(buffer, length, &mut data)?;
            } else {
                return Err(Setting::DmaDescriptor);
            }
            if data.len() > bytes {
                return Err(Setting::DmaLength);
            }
            if head & SUC_EOF != 0 {
                if data.len() != bytes {
                    return Err(Setting::DmaLength);
                }
                self.started[channel] = None;
                self.regs[channel][((OUT + IN_SUC_EOF_DES_ADDR) / 4) as usize] = at;
                self.regs[channel][((OUT + IN_DSCR) / 4) as usize] = next;
                return Ok((channel, data));
            }
            at = next;
        }
        Err(Setting::DmaDescriptor)
    }

    /// Latches OUT completion interrupts for `channel`.
    pub(crate) fn finish_send(&mut self, channel: usize) {
        self.regs[channel][((OUT + IN_INT_RAW) / 4) as usize] |= OUT_DONE | OUT_EOF | OUT_TOTAL_EOF;
    }

    /// Validates the unique IN channel started for `peripheral` and builds a [`ReceivePlan`] for
    /// writing `bytes` bytes into its SRAM descriptor list. Leaves the channel active until
    /// [`Self::finish_receive`] is called.
    pub(crate) fn prepare_receive(
        &self,
        peripheral: u32,
        bytes: usize,
        mut byte: impl FnMut(u32) -> u8,
    ) -> Result<ReceivePlan, Setting> {
        let mut receiving = (0..CHANNELS).filter(|&channel| {
            self.in_started[channel].is_some()
                && self.regs[channel][(IN_PERI_SEL / 4) as usize] & 0x3f == peripheral
        });
        let (Some(channel), None) = (receiving.next(), receiving.next()) else {
            return Err(Setting::DmaLink);
        };
        let check_owner = self.regs[channel][(IN_CONF1 / 4) as usize] & CHECK_OWNER != 0;
        let mut at = self.in_started[channel].expect("in_started");
        let mut remaining = bytes;
        let mut buffers = Vec::new();
        let mut writebacks = Vec::new();

        for _ in 0..=MOST_DESCRIPTORS {
            if !at.is_multiple_of(4) || !inside_sram(at, 12) {
                return Err(Setting::DmaDescriptor);
            }
            let [head, buffer, next] = [at, at + 4, at + 8]
                .map(|word| u32::from_le_bytes([0, 1, 2, 3].map(|k| byte(word + k))));
            let size = (head & 0xfff) as usize;
            if (check_owner && head & OWNER == 0)
                || (size == 0 && remaining > 0)
                || (size > 0 && !inside_sram(buffer, size as u32))
            {
                return Err(Setting::DmaDescriptor);
            }
            let take = remaining.min(size);
            remaining -= take;
            buffers.push((buffer, take));
            let is_eof = remaining == 0;
            // Descriptor writeback: clear OWNER, write received `length`, set SUC_EOF on last.
            let cleared = head & !(OWNER | SUC_EOF | (0xfff << 12));
            let new_head = cleared | ((take as u32) << 12) | if is_eof { SUC_EOF } else { 0 };
            writebacks.push((at, new_head));
            if is_eof {
                return Ok(ReceivePlan {
                    channel,
                    eof_desc: at,
                    buffers,
                    writebacks,
                });
            }
            if next == 0 {
                return Err(Setting::DmaLength);
            }
            at = next;
        }
        Err(Setting::DmaDescriptor)
    }

    /// Marks `plan`'s IN channel as parked, records `IN_SUC_EOF_DES_ADDR`, and latches
    /// `IN_DONE | IN_SUC_EOF`.
    pub(crate) fn finish_receive(&mut self, plan: &ReceivePlan) {
        let ch = plan.channel;
        self.in_started[ch] = None;
        self.regs[ch][(IN_SUC_EOF_DES_ADDR / 4) as usize] = plan.eof_desc;
        self.regs[ch][(IN_DSCR / 4) as usize] = plan.eof_desc;
        self.regs[ch][(IN_INT_RAW / 4) as usize] |= IN_DONE | IN_SUC_EOF;
    }
}

fn inside_sram(addr: u32, len: u32) -> bool {
    inside(&DMA_RAM, addr, len)
}

fn inside(window: &Range<u32>, addr: u32, len: u32) -> bool {
    window.contains(&addr) && u64::from(addr) + u64::from(len) <= u64::from(window.end)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const CH: u32 = 2 * 0xc0;

    /// A memory of words, 0 where none was put.
    #[derive(Default)]
    struct Memory(BTreeMap<u32, u32>);

    impl Memory {
        fn put(&mut self, addr: u32, bytes: &[u8]) {
            for (k, &byte) in bytes.iter().enumerate() {
                let at = addr + k as u32;
                let word = self.0.entry(at & !3).or_default();
                *word = (*word & !(0xff << (8 * (at & 3)))) | u32::from(byte) << (8 * (at & 3));
            }
        }

        fn get(&self, addr: u32, len: usize) -> Vec<u8> {
            (addr..addr + len as u32).map(self.byte()).collect()
        }

        /// A descriptor at `at` for `buffer`'s `length` bytes, then `next`.
        fn descriptor(&mut self, at: u32, length: u32, eof: bool, buffer: u32, next: u32) {
            let head = OWNER | if eof { SUC_EOF } else { 0 } | length << 12 | length;
            for (k, word) in [head, buffer, next].into_iter().enumerate() {
                self.0.insert(at + 4 * k as u32, word);
            }
        }

        fn byte(&self) -> impl Fn(u32) -> u8 + '_ {
            |addr| (self.0.get(&(addr & !3)).copied().unwrap_or(0) >> (8 * (addr & 3))) as u8
        }
    }

    /// An `external` reader for a test with no external RAM.
    fn sram_only(_: u32, _: u32, _: &mut Vec<u8>) -> Result<(), Setting> {
        panic!("no buffer in external RAM")
    }

    fn start(gdma: &mut Gdma, at: u32, peripheral: u32) {
        assert_eq!(gdma.write(CH + OUT + IN_PERI_SEL, peripheral), Ok(true));
        assert_eq!(gdma.write(CH + OUT, RST), Ok(true));
        assert_eq!(gdma.write(CH + OUT, 0), Ok(true));
        assert_eq!(
            gdma.write(CH + OUT + IN_LINK, at & OUTLINK_ADDR | OUTLINK_START),
            Ok(true)
        );
    }

    #[test]
    fn a_started_channel_sends_each_buffer_through_the_eof_and_is_then_spent() {
        let mut memory = Memory::default();
        memory.put(0x3fca_0001, b"hello ");
        memory.put(0x3fcb_0000, b"world");
        memory.descriptor(0x3fce_a5d8, 6, false, 0x3fca_0001, 0x3fce_a600);
        memory.descriptor(0x3fce_a600, 5, true, 0x3fcb_0000, 0);
        let mut gdma = Gdma::new();
        start(&mut gdma, 0x3fce_a5d8, SPI2);
        assert_eq!(
            gdma.read(CH + OUT + IN_LINK),
            Some(0xea5d8),
            "running, not parked"
        );
        assert_eq!(
            gdma.send(SPI2, 11, memory.byte(), sram_only).as_deref(),
            Ok(&b"hello world"[..])
        );
        assert_eq!(gdma.read(CH + OUT + IN_LINK), Some(0xea5d8 | OUTLINK_PARK));
        assert_eq!(gdma.read(CH + OUT + IN_SUC_EOF_DES_ADDR), Some(0x3fce_a600));
        assert_eq!(
            gdma.read(CH + OUT + IN_INT_RAW),
            Some(OUT_DONE | OUT_EOF | OUT_TOTAL_EOF)
        );
        assert_eq!(
            gdma.send(SPI2, 11, memory.byte(), sram_only),
            Err(Setting::DmaLink)
        );
    }

    #[test]
    fn in_channel_writes_back_descriptors_and_raises_interrupt() {
        let mut memory = Memory::default();
        memory.descriptor(0x3fce_0000, 10, false, 0x3fca_0000, 0x3fce_0010);
        memory.descriptor(0x3fce_0010, 16, false, 0x3fcb_0000, 0);
        let mut gdma = Gdma::new();
        gdma.write(CH + IN_PERI_SEL, aes::PERIPHERAL).unwrap();
        gdma.write(CH + IN_INT_ENA, IN_DONE | IN_SUC_EOF).unwrap();
        gdma.write(CH + IN_LINK, 0xe_0000 | INLINK_START).unwrap();
        assert_eq!(gdma.read(CH + IN_LINK), Some(0xe_0000), "not parked");
        assert_eq!(gdma.interrupt_sources(), 0);

        let payload = b"0123456789abcdef";
        let plan = gdma
            .prepare_receive(aes::PERIPHERAL, payload.len(), memory.byte())
            .unwrap();
        let mut pos = 0;
        for &(buf, len) in &plan.buffers {
            memory.put(buf, &payload[pos..pos + len]);
            pos += len;
        }
        for &(desc, head) in &plan.writebacks {
            memory.0.insert(desc, head);
        }
        gdma.finish_receive(&plan);

        assert_eq!(memory.get(0x3fca_0000, 10), &payload[..10]);
        assert_eq!(memory.get(0x3fcb_0000, 6), &payload[10..]);
        // First descriptor: owner=0, suc_eof=0, length=10, size=10
        assert_eq!(memory.0[&0x3fce_0000], (10 << 12) | 10);
        // Second descriptor: owner=0, suc_eof=1, length=6, size=16
        assert_eq!(memory.0[&0x3fce_0010], SUC_EOF | (6 << 12) | 16);
        assert_eq!(gdma.read(CH + IN_LINK), Some(0xe_0000 | INLINK_PARK));
        assert_eq!(gdma.read(CH + IN_SUC_EOF_DES_ADDR), Some(0x3fce_0010));
        assert_eq!(gdma.read(CH + IN_INT_ST), Some(IN_DONE | IN_SUC_EOF));
        assert_eq!(gdma.interrupt_sources(), 1u128 << (IN_SOURCE0 + 2));

        gdma.write(CH + IN_INT_CLR, IN_DONE | IN_SUC_EOF).unwrap();
        assert_eq!(gdma.interrupt_sources(), 0);
    }

    #[test]
    fn a_list_that_does_not_hold_the_transfer_lies_outside_sram_or_loops_refuses_it() {
        let mut memory = Memory::default();
        memory.descriptor(0x3fce_0000, 4, true, 0x3fca_0000, 0);
        memory.descriptor(0x3fce_0010, 4, true, 0x4037_8000, 0);
        memory.descriptor(0x3fce_0020, 0, false, 0x3fca_0000, 0x3fce_0020);
        memory.descriptor(0x3fce_0030, 4, false, 0x3fca_0000, 0x3fce_0030);
        memory.descriptor(0x3fc8_0000, 4, true, 0x3fca_0000, 0);
        let refused = |at: u32, bytes: usize| {
            let mut gdma = Gdma::new();
            start(&mut gdma, at, SPI2);
            gdma.send(SPI2, bytes, memory.byte(), sram_only)
        };
        assert_eq!(refused(0x3fce_0000, 4).map(|data| data.len()), Ok(4));
        assert_eq!(refused(0x3fce_0000, 5), Err(Setting::DmaLength));
        assert_eq!(refused(0x3fce_0000, 3), Err(Setting::DmaLength));
        assert_eq!(refused(0x3fce_0010, 4), Err(Setting::DmaDescriptor));
        assert_eq!(refused(0x3fc0_0000, 4), Err(Setting::DmaDescriptor));
        assert_eq!(refused(0x3fc8_0000, 4), Err(Setting::DmaDescriptor));
        assert_eq!(
            refused(0x3fce_0020, 4),
            Err(Setting::DmaDescriptor),
            "a loop"
        );
        assert_eq!(
            refused(0x3fce_0030, 8),
            Err(Setting::DmaLength),
            "a loop that holds bytes, as soon as it holds more than the transfer"
        );
    }

    /// A buffer in external RAM goes to the external reader, between the SRAM buffers around it
    /// in the list, whatever the block size but the reserved one. A descriptor there, or a buffer
    /// that runs past the window, is refused before anything is read.
    #[test]
    fn a_buffer_in_external_ram_is_read_by_the_external_reader() {
        let mut memory = Memory::default();
        memory.put(0x3fca_0000, b"ab");
        memory.put(0x3fca_0010, b"yz");
        memory.descriptor(0x3fce_0000, 2, false, 0x3fca_0000, 0x3fce_0010);
        memory.descriptor(0x3fce_0010, 5, false, 0x3c01_2345, 0x3fce_0020);
        memory.descriptor(0x3fce_0020, 2, true, 0x3fca_0010, 0);
        memory.descriptor(0x3fce_0030, 4, true, 0x3dff_fffd, 0);
        memory.descriptor(0x3fce_0040, 1, false, 0x3fca_0000, 0x3c00_0000);
        let external = |addr: u32, len: u32, data: &mut Vec<u8>| {
            assert_eq!((addr, len), (0x3c01_2345, 5));
            data.extend_from_slice(b"PSRAM");
            Ok(())
        };
        for block in 0..3 {
            let mut gdma = Gdma::new();
            start(&mut gdma, 0x3fce_0000, SPI2);
            let conf1 = block << OUT_EXT_MEM_BK_SIZE_SHIFT;
            gdma.write(CH + OUT + IN_CONF1, conf1).unwrap();
            assert_eq!(
                gdma.send(SPI2, 9, memory.byte(), external).as_deref(),
                Ok(&b"abPSRAMyz"[..]),
                "{block}"
            );
        }
        let mut gdma = Gdma::new();
        start(&mut gdma, 0x3fce_0000, SPI2);
        let reserved = EXT_MEM_BK_SIZE_RESERVED << OUT_EXT_MEM_BK_SIZE_SHIFT;
        gdma.write(CH + OUT + IN_CONF1, reserved).unwrap();
        assert_eq!(
            gdma.send(SPI2, 9, memory.byte(), external),
            Err(Setting::DmaBlockSize)
        );
        let refused = |at: u32| {
            let mut gdma = Gdma::new();
            start(&mut gdma, at, SPI2);
            gdma.send(SPI2, 4, memory.byte(), sram_only)
        };
        assert_eq!(refused(0x3fce_0030), Err(Setting::DmaDescriptor), "past");
        assert_eq!(
            refused(0x3fce_0040),
            Err(Setting::DmaDescriptor),
            "a next descriptor in external RAM"
        );
        let refusing = |_: u32, _: u32, _: &mut Vec<u8>| Err(Setting::DmaExternal);
        let mut gdma = Gdma::new();
        start(&mut gdma, 0x3fce_0000, SPI2);
        assert_eq!(
            gdma.send(SPI2, 9, memory.byte(), refusing),
            Err(Setting::DmaExternal)
        );
    }

    /// At reset a peripheral may read all of external RAM. Moved boundaries and cleared read
    /// bits bar areas 0 and 3 and an area whose bit is clear, and a range must lie wholly in
    /// what may be read.
    #[test]
    fn the_edma_permissions_bound_what_a_peripheral_reads() {
        let reset = Edma {
            boundaries: EDMA_BOUNDARIES.map(|(_, value)| value),
            attr: EDMA_ATTR_RESET,
        };
        assert!(reset.reads(0x3c00_0000, 1) && reset.reads(0x3dff_ff00, 0x100));
        // Area 1 is 0x3c01_0000..0x3c02_0000, area 2 0x3c02_0000..0x3c03_0000.
        let split = |attr| Edma {
            boundaries: [0x10, 0x20, 0x30],
            attr,
        };
        for (attr, addr, len, reads) in [
            (0xf, 0x3c00_fff0, 0x10, false),
            (0xf, 0x3c00_fff0, 0x20, false),
            (0xf, 0x3c01_0000, 0x2_0000, true),
            (0xf, 0x3c02_fff0, 0x20, false),
            (0x3, 0x3c01_fff0, 0x10, true),
            (0x3, 0x3c01_fff0, 0x20, false),
            (0xc, 0x3c01_fff0, 0x10, false),
            (0xc, 0x3c02_0000, 0x1_0000, true),
            (0x2, 0x3c01_0000, 1, false),
        ] {
            assert_eq!(
                split(attr).reads(addr, len),
                reads,
                "{attr:#x} {addr:#x} {len:#x}"
            );
        }
    }

    #[test]
    fn the_owner_check_refuses_a_descriptor_the_cpu_owns() {
        let mut memory = Memory::default();
        memory.descriptor(0x3fce_0000, 4, true, 0x3fca_0000, 0);
        memory.0.insert(0x3fce_0000, SUC_EOF | 4 << 12 | 4);
        let mut gdma = Gdma::new();
        start(&mut gdma, 0x3fce_0000, SPI2);
        assert_eq!(
            gdma.send(SPI2, 4, memory.byte(), sram_only)
                .map(|d| d.len()),
            Ok(4)
        );
        start(&mut gdma, 0x3fce_0000, SPI2);
        gdma.write(CH + OUT + IN_CONF1, CHECK_OWNER).unwrap();
        assert_eq!(
            gdma.send(SPI2, 4, memory.byte(), sram_only),
            Err(Setting::DmaDescriptor)
        );
    }

    #[test]
    fn only_a_started_channel_on_the_peripheral_feeds_it_and_a_reset_or_stop_drops_the_link() {
        let mut memory = Memory::default();
        memory.descriptor(0x3fce_0000, 1, true, 0x3fca_0000, 0);
        let mut gdma = Gdma::new();
        start(&mut gdma, 0x3fce_0000, sha::PERIPHERAL);
        assert_eq!(
            gdma.send(SPI2, 1, memory.byte(), sram_only),
            Err(Setting::DmaLink),
            "the SHA accelerator's"
        );
        gdma.write(CH + OUT + IN_LINK, OUTLINK_STOP).unwrap();
        for drop in [(OUT, RST), (OUT + IN_LINK, OUTLINK_STOP)] {
            start(&mut gdma, 0x3fce_0000, SPI2);
            gdma.write(CH + drop.0, drop.1).unwrap();
            assert_eq!(
                gdma.send(SPI2, 1, memory.byte(), sram_only),
                Err(Setting::DmaLink),
                "{drop:x?}"
            );
        }
        start(&mut gdma, 0x3fce_0000, SPI2);
        gdma.write(OUT + IN_PERI_SEL, SPI2).unwrap();
        gdma.write(OUT + IN_LINK, OUTLINK_START).unwrap();
        assert_eq!(
            gdma.send(SPI2, 1, memory.byte(), sram_only),
            Err(Setting::DmaLink),
            "two channels"
        );
    }

    #[test]
    fn a_link_the_model_does_not_feed_or_a_peri_sel_change_while_started_is_refused() {
        let mut gdma = Gdma::new();
        for peripheral in [2, 3, 5, 0x3f] {
            gdma.write(CH + OUT + IN_PERI_SEL, peripheral).unwrap();
            assert_eq!(
                gdma.write(CH + OUT + IN_LINK, 0x1234 | OUTLINK_START),
                Err("link_peripheral"),
                "{peripheral}"
            );
            assert_eq!(gdma.read(CH + OUT + IN_LINK), Some(OUTLINK_PARK));
        }
        let list = 0xe_0000 | INLINK_START;
        gdma.write(CH + IN_PERI_SEL, 3).unwrap();
        assert_eq!(
            gdma.write(CH + IN_LINK, list),
            Err("link_peripheral"),
            "I2S0"
        );
        assert_eq!(gdma.read(CH + IN_LINK), Some(0x0110_0000));
        gdma.write(CH + IN_PERI_SEL, aes::PERIPHERAL).unwrap();
        assert_eq!(
            gdma.write(CH + IN_LINK, INLINK_START),
            Ok(true),
            "AES with no descriptor"
        );
        assert_eq!(
            gdma.write(CH + IN_LINK, list),
            Ok(true),
            "AES with SRAM descriptor"
        );
        assert_eq!(
            gdma.write(CH + IN_PERI_SEL, SPI2),
            Err("peri_sel_while_started")
        );
        gdma.write(CH + IN_LINK, INLINK_STOP).unwrap();
        for spi in [SPI2, SPI3] {
            assert_eq!(gdma.write(CH + IN_PERI_SEL, spi), Ok(true), "no list");
            assert_eq!(gdma.write(CH + IN_LINK, list), Ok(true), "SPI {spi}");
            assert_eq!(
                gdma.write(CH + IN_PERI_SEL, 3),
                Err("peri_sel_while_started")
            );
            for drop in [(IN_LINK, INLINK_STOP), (IN_CONF0, RST)] {
                gdma.write(CH + drop.0, drop.1).unwrap();
                assert_eq!(gdma.write(CH + IN_PERI_SEL, 3), Ok(true), "{drop:x?}");
                gdma.write(CH + IN_PERI_SEL, spi).unwrap();
                gdma.write(CH + IN_LINK, list).unwrap();
            }
            gdma.write(CH + IN_LINK, INLINK_STOP).unwrap();
        }
        start(&mut gdma, 0x3fce_0000, SPI2);
        assert_eq!(
            gdma.write(CH + OUT + IN_PERI_SEL, sha::PERIPHERAL),
            Err("peri_sel_while_started")
        );
        assert_eq!(gdma.write(CH + OUT + IN_PERI_SEL, SPI2), Ok(true));
        gdma.write(CH + OUT + IN_LINK, OUTLINK_STOP).unwrap();
        start(&mut gdma, 0x3fce_0000, SPI3);
        assert_eq!(
            gdma.read(CH + OUT + IN_LINK),
            Some(0xe_0000),
            "SPI3 running"
        );
        gdma.write(CH + OUT + IN_LINK, OUTLINK_STOP).unwrap();
        start(&mut gdma, 0x3fce_0000, sha::PERIPHERAL);
        assert_eq!(gdma.read(CH + OUT + IN_LINK), Some(0xe_0000), "running");
    }

    #[test]
    fn the_registers_reset_as_the_header_says_and_keep_their_fields() {
        let gdma = Gdma::new();
        for (offset, value) in RESET {
            assert_eq!(gdma.read(4 * 0xc0 + offset), Some(value), "{offset:#x}");
        }
        assert_eq!(gdma.read(5 * 0xc0), None);
        assert_eq!(gdma.read(0x18), None, "INFIFO_STATUS is not kept");
        let mut gdma = Gdma::new();
        gdma.write(OUT, 0x30).unwrap();
        gdma.write(OUT + IN_INT_ENA, 0x3).unwrap();
        assert_eq!(gdma.read(OUT), Some(0x30));
        assert_eq!(gdma.read(OUT + IN_INT_ST), Some(0));
        gdma.write(IN_LINK, 0x1234 | INLINK_RESTART).unwrap();
        assert_eq!(gdma.read(IN_LINK), Some(0x1234 | INLINK_PARK));
    }
}
