//! The serial a session keeps, decoded as UTF-8 as it arrives. The replies show this text and
//! `serial contains` searches it. Only the tail is kept, so a long run stays bounded. A failed
//! `serial contains` says when earlier text was dropped.

use orbe_engine::SerialCursor;

use crate::reply::{Change, held};

/// The serial text a failed `serial contains` shows, from the end.
const SERIAL_SHOWN: usize = 200;

/// 64 KiB is about six seconds at 115200 8N1, past the longest `serial contains` lookback the
/// tests use (one second of flood).
const SERIAL_CAP: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct Serial {
    pub(super) cursor: SerialCursor,
    /// The tail of the whole characters so far. A byte that starts no character is U+FFFD.
    text: String,
    /// The bytes since `open`.
    count: usize,
    /// UTF-8 bytes dropped from the front of `text`.
    dropped: usize,
    /// The bytes of a character whose last bytes have not reached the session, with their
    /// start bits.
    held: Vec<(u8, u64)>,
}

/// The text one batch of bytes completed: where it starts in the serial's text, and the end
/// of each character in it with the start bit of that character's last byte.
#[derive(Debug, Default)]
pub(super) struct Arrived {
    from: usize,
    ends: Vec<(usize, u64)>,
}

impl Serial {
    /// Decodes bytes as they arrive. A character whose last bytes have not arrived waits for
    /// them, unless the session has ended, when it is U+FFFD.
    pub(super) fn arrive(
        &mut self,
        bytes: impl Iterator<Item = (u8, u64)>,
        ended: bool,
    ) -> Arrived {
        let mut raw = std::mem::take(&mut self.held);
        let before = raw.len();
        raw.extend(bytes);
        self.count += raw.len() - before;
        let data: Vec<u8> = raw.iter().map(|&(byte, _)| byte).collect();
        let mut arrived = Arrived {
            from: self.text.len(),
            ends: Vec::new(),
        };
        let mut read = 0;
        for chunk in data.utf8_chunks() {
            for c in chunk.valid().chars() {
                read += c.len_utf8();
                self.text.push(c);
                arrived.ends.push((self.text.len(), raw[read - 1].1));
            }
            let invalid = chunk.invalid();
            if invalid.is_empty() {
                continue;
            }
            let unfinished = read + invalid.len() == data.len()
                && std::str::from_utf8(invalid).is_err_and(|e| e.error_len().is_none());
            if unfinished && !ended {
                self.held = raw[read..].to_vec();
                break;
            }
            read += invalid.len();
            self.text.push(char::REPLACEMENT_CHARACTER);
            arrived.ends.push((self.text.len(), raw[read - 1].1));
        }
        self.clip(&mut arrived);
        arrived
    }

    /// Drops the front of `text` down to [`SERIAL_CAP`], on a character boundary, and moves
    /// `arrived` onto what remains. A match that ends in this batch still lines up.
    fn clip(&mut self, arrived: &mut Arrived) {
        if self.text.len() <= SERIAL_CAP {
            return;
        }
        let mut drop = self.text.len() - SERIAL_CAP;
        while drop < self.text.len() && !self.text.is_char_boundary(drop) {
            drop += 1;
        }
        if drop == 0 {
            return;
        }
        self.text.drain(..drop);
        self.dropped += drop;
        arrived.from = arrived.from.saturating_sub(drop);
        arrived.ends.retain_mut(|(at, _)| {
            if *at <= drop {
                return false;
            }
            *at -= drop;
            true
        });
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// Absolute UTF-8 index of the first byte of [`Self::text`]. Bytes before this were trimmed.
    pub(super) fn start(&self) -> u64 {
        self.dropped as u64
    }

    pub(super) fn held(&self) -> usize {
        self.held.len()
    }

    pub(super) fn contains(&self, needle: &str) -> bool {
        self.text.contains(needle)
    }

    /// The start bit of the byte that completed the first match of `needle` that `arrived`
    /// completed.
    pub(super) fn met(&self, arrived: &Arrived, needle: &str) -> Option<u64> {
        let mut start = arrived.from.saturating_sub(needle.len().saturating_sub(1));
        while !self.text.is_char_boundary(start) {
            start -= 1;
        }
        let end = start + self.text[start..].find(needle)? + needle.len();
        arrived
            .ends
            .iter()
            .find(|&&(at, _)| at >= end)
            .map(|&(_, at_ps)| at_ps)
    }

    /// The text `arrived` completed, by `by_ps`, the time the session read it.
    pub(super) fn change(&self, arrived: &Arrived, by_ps: u64) -> Option<Change> {
        let &(_, sent_at_ps) = arrived.ends.last()?;
        Some(Change::Serial {
            by_ps,
            sent_at_ps,
            text: self.text[arrived.from..].to_string(),
        })
    }

    pub(super) fn actual(&self) -> String {
        if self.count == 0 {
            return "no serial".to_string();
        }
        let held = held(self.held.len());
        if self.dropped == 0 && self.text.len() <= SERIAL_SHOWN {
            let note = held.as_ref().map(|a| format!(" ({a})")).unwrap_or_default();
            return format!("serial {:?}{note}", self.text);
        }
        let mut from = self.text.len().saturating_sub(SERIAL_SHOWN);
        while from < self.text.len() && !self.text.is_char_boundary(from) {
            from += 1;
        }
        let note = held.map(|a| format!("; {a}")).unwrap_or_default();
        let trimmed = if self.dropped == 0 {
            ""
        } else {
            "; earlier output trimmed"
        };
        let body = if self.text.len() <= SERIAL_SHOWN {
            format!("serial {:?}", self.text)
        } else {
            format!("serial ends {:?}", &self.text[from..])
        };
        format!("{body} ({} bytes in all{note}{trimmed})", self.count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::live::{FrameState, Sample};
    use crate::viewer::Feed;
    use serde_json::Value;

    fn arrive(serial: &mut Serial, bytes: &[u8], at_ps: u64, ended: bool) -> Option<Change> {
        let timed = bytes.iter().zip(at_ps..).map(|(&b, at)| (b, at));
        let arrived = serial.arrive(timed, ended);
        serial.change(&arrived, at_ps + 50)
    }

    fn change(by_ps: u64, sent_at_ps: u64, text: &str) -> Option<Change> {
        Some(Change::Serial {
            by_ps,
            sent_at_ps,
            text: text.into(),
        })
    }

    #[test]
    fn a_character_split_across_batches_shows_once_whole() {
        let mut serial = Serial::default();
        assert_eq!(
            arrive(&mut serial, b"caf\xc3", 100, false),
            change(150, 102, "caf")
        );
        assert_eq!(
            serial.actual(),
            "serial \"caf\" (1 byte of a character held until the rest arrives)"
        );
        assert_eq!(
            arrive(&mut serial, b"\xa9 ok\xff", 200, false),
            change(250, 204, "é ok\u{fffd}"),
            "an invalid byte shows as U+FFFD at once"
        );
        assert!(
            serial.contains("é ok\u{fffd}"),
            "a match reads the text shown"
        );
        assert_eq!(arrive(&mut serial, b"\xe2\x82", 300, false), None);
        assert_eq!(serial.held(), 2);
        assert_eq!(
            arrive(&mut serial, b"", 400, true),
            change(450, 301, "\u{fffd}"),
            "once the session has ended no more bytes come"
        );
        assert_eq!(serial.actual(), "serial \"café ok\u{fffd}\u{fffd}\"");
    }

    #[test]
    fn a_match_meets_at_the_byte_that_completed_it() {
        let mut serial = Serial::default();
        let first = serial.arrive([(b'a', 10), (0xc3, 20)].into_iter(), false);
        assert_eq!(serial.met(&first, "aé"), None);
        let second = serial.arrive([(0xa9, 30), (b'b', 40)].into_iter(), false);
        assert_eq!(serial.met(&second, "aé"), Some(30));
        assert_eq!(serial.met(&second, "b"), Some(40));
    }

    fn push(serial: &mut Serial, bytes: &[u8]) {
        let timed = bytes
            .iter()
            .copied()
            .enumerate()
            .map(|(i, b)| (b, i as u64));
        serial.arrive(timed, false);
    }

    #[test]
    fn the_tail_stays_within_the_cap_under_a_long_stream() {
        let mut serial = Serial::default();
        let waves = SERIAL_CAP * 3 + 50;
        let mut bytes: Vec<u8> = (0..waves).map(|i| b'a' + (i % 26) as u8).collect();
        bytes[..5].copy_from_slice(b"EARLY");
        let cut = waves - SERIAL_CAP;
        bytes[cut - 2..cut + 2].copy_from_slice(b"SPAN");
        bytes[cut + 2..cut + 6].copy_from_slice(b"TAIL");
        bytes[waves - 4..].copy_from_slice(b"WXYZ");
        for chunk in bytes.chunks(1000) {
            push(&mut serial, chunk);
        }
        assert!(serial.text().len() <= SERIAL_CAP, "{}", serial.text().len());
        assert!(serial.count > SERIAL_CAP, "{}", serial.count);
        assert!(serial.contains("WXYZ"), "the tail is still searched");
        assert!(
            serial.contains("TAIL"),
            "a match just inside the tail passes"
        );
        assert!(
            !serial.contains("EARLY"),
            "a match wholly before the tail is gone"
        );
        assert!(
            !serial.contains("SPAN"),
            "a match split by the drop is not wholly in the tail"
        );
        assert!(
            serial.actual().contains("earlier output trimmed"),
            "{}",
            serial.actual()
        );
    }

    #[test]
    fn a_match_before_the_cap_still_passes() {
        let mut serial = Serial::default();
        let mut bytes = vec![b'.'; SERIAL_CAP - 10];
        bytes[..4].copy_from_slice(b"KEEP");
        push(&mut serial, &bytes);
        assert!(serial.contains("KEEP"));
        assert!(!serial.actual().contains("trimmed"), "{}", serial.actual());
        push(&mut serial, b"more-text");
        assert!(serial.text().len() <= SERIAL_CAP);
        assert_eq!(serial.dropped, 0);
        assert!(serial.contains("KEEP"));
    }

    #[test]
    fn a_match_spanning_the_drop_boundary_still_passes() {
        let mut serial = Serial::default();
        let mut first = vec![b'.'; SERIAL_CAP - 2];
        first.extend_from_slice(b"AB");
        push(&mut serial, &first);
        assert!(serial.contains("AB"));
        let arrived = serial.arrive([(b'C', 10_000), (b'D', 10_001)].into_iter(), false);
        assert!(
            serial.contains("ABCD"),
            "AB was already kept and CD arrived as the front was dropped"
        );
        assert_eq!(serial.met(&arrived, "ABCD"), Some(10_001));
        assert!(serial.text().len() <= SERIAL_CAP);
        assert!(serial.dropped > 0);
        assert!(
            serial.actual().contains("earlier output trimmed"),
            "{}",
            serial.actual()
        );
    }

    /// What a page keeps when it applies each frame and does not itself trim. `replaces` counts
    /// frames that were not an append, and `trims` counts frames that said earlier bytes were
    /// left out.
    struct Page {
        text: String,
        end: u64,
        replaces: usize,
        trims: usize,
    }

    impl Page {
        fn apply(&mut self, frame: &Value) {
            let Some(serial) = frame.get("serial") else {
                return;
            };
            let from = serial["from"].as_u64().unwrap();
            let piece = serial["text"].as_str().unwrap();
            let replace = serial["replace"].as_bool() == Some(true) || from != self.end;
            if serial["trimmed"].as_bool() == Some(true) {
                self.trims += 1;
            }
            if replace {
                self.replaces += 1;
                self.text = piece.to_string();
            } else {
                self.text.push_str(piece);
            }
            self.end = from + piece.len() as u64;
        }
    }

    fn paused() -> Sample {
        Sample {
            t_ps: 0,
            state: FrameState::Paused,
            pins: vec![],
            leds: vec![],
            switches: vec![],
            pixels: vec![],
            horns: vec![],
            screens: vec![],
            world: vec![],
            params: vec![],
            diagnostics: 0,
            warning: None,
            fault: None,
        }
    }

    fn deliver(feed: &mut Feed, serial: &Serial, page: &mut Page) {
        for frame in feed.burst(
            paused(),
            serial.text(),
            serial.start(),
            &crate::live::NetworkLines::default(),
            None,
        ) {
            page.apply(&frame);
        }
    }

    /// `bytes` arrive `per_frame` at a time, and the viewer is caught up after each arrival.
    fn play(bytes: &[u8], per_frame: usize) -> Page {
        let mut serial = Serial::default();
        let mut feed = Feed::default();
        let mut page = Page {
            text: String::new(),
            end: 0,
            replaces: 0,
            trims: 0,
        };
        for chunk in bytes.chunks(per_frame) {
            push(&mut serial, chunk);
            deliver(&mut feed, &serial, &mut page);
        }
        page
    }

    #[test]
    fn repeated_lines_reach_the_viewer_after_every_trim() {
        let stream = "Hello, world!\n".repeat(20_000);
        for per_frame in [5, 14, 384, 4_000] {
            let page = play(stream.as_bytes(), per_frame);
            assert_eq!(page.replaces, 0, "per {per_frame}");
            assert_eq!(page.trims, 0, "per {per_frame}");
            assert_eq!(page.text, stream, "per {per_frame}");
        }
    }

    #[test]
    fn distinct_lines_reach_the_viewer_after_every_trim() {
        let stream: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
        assert!(stream.len() > SERIAL_CAP);
        for per_frame in [5, 14, 384, 4_000] {
            let page = play(stream.as_bytes(), per_frame);
            assert_eq!(page.replaces, 0, "per {per_frame}");
            assert_eq!(page.text, stream, "per {per_frame}");
        }
    }

    /// The bytes up to the cap arrive in large pieces. The bytes across the cap, where a trim
    /// can split a character, arrive `fine` at a time.
    fn play_cut(bytes: &[u8], fine: usize) -> Page {
        let mut serial = Serial::default();
        let mut feed = Feed::default();
        let mut page = Page {
            text: String::new(),
            end: 0,
            replaces: 0,
            trims: 0,
        };
        let head = bytes.len().min(SERIAL_CAP.saturating_sub(8));
        for chunk in bytes[..head].chunks(4_000) {
            push(&mut serial, chunk);
            deliver(&mut feed, &serial, &mut page);
        }
        for chunk in bytes[head..].chunks(fine) {
            push(&mut serial, chunk);
            deliver(&mut feed, &serial, &mut page);
        }
        page
    }

    #[test]
    fn a_multibyte_character_at_the_cut_arrives_whole() {
        for glyph in ["é", "€", "😀"] {
            let stream = glyph.repeat(SERIAL_CAP / glyph.len() + 2_000);
            for fine in [1, 2, 3, 5] {
                let page = play_cut(stream.as_bytes(), fine);
                assert_eq!(page.replaces, 0, "{glyph} fine {fine}");
                assert_eq!(page.text, stream, "{glyph} fine {fine}");
            }
            for per_frame in [384, 4_000, 6_000] {
                let page = play(stream.as_bytes(), per_frame);
                assert_eq!(page.replaces, 0, "{glyph} per {per_frame}");
                assert_eq!(page.text, stream, "{glyph} per {per_frame}");
            }
        }
    }

    #[test]
    fn a_viewer_that_misses_trimmed_bytes_is_told_once() {
        let line = "Hello, world!\n";
        let mut serial = Serial::default();
        let mut feed = Feed::default();
        let mut page = Page {
            text: String::new(),
            end: 0,
            replaces: 0,
            trims: 0,
        };
        push(&mut serial, line.repeat(100).as_bytes());
        deliver(&mut feed, &serial, &mut page);
        assert_eq!(page.text, line.repeat(100));
        assert_eq!(page.replaces, 0);

        push(&mut serial, line.repeat(20_000).as_bytes());
        assert!(
            serial.start() > page.end,
            "the tail dropped bytes the viewer never got"
        );
        deliver(&mut feed, &serial, &mut page);
        assert_eq!(page.replaces, 1, "the gap is one replace");
        assert_eq!(page.trims, 1, "the gap says earlier output was trimmed");
        assert_eq!(page.text, serial.text());
        assert_eq!(page.end, serial.start() + serial.text().len() as u64);

        let more = line.repeat(30);
        let before = page.text.len();
        push(&mut serial, more.as_bytes());
        deliver(&mut feed, &serial, &mut page);
        assert_eq!(
            page.replaces, 1,
            "keeping up after the gap does not replace again"
        );
        assert_eq!(page.trims, 1);
        assert_eq!(page.text.len(), before + more.len());
        assert!(page.text.ends_with(&more));
    }
}
