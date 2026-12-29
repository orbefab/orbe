//! An MP4 of H.264 pictures, each with a length of its own.

use rusty_h264_common::YuvFrame;
use rusty_h264_encoder::{Encoder, EncoderConfig};

/// The quantizer of every picture. The whole screen stays sharp at 20, and moves stay small.
const QP: u8 = 20;

pub(super) struct Film {
    /// The screen's width in dots, and how many pixels a dot takes each way.
    dots: usize,
    scale: usize,
    encoder: Encoder,
    frame: YuvFrame,
    /// The sequence and picture settings a player reads before the pictures.
    settings: [Vec<u8>; 2],
    pictures: Vec<Vec<u8>>,
    /// The pictures a player can start from, counted from 1.
    whole: Vec<u32>,
}

impl Film {
    pub(super) fn new(width: usize, height: usize, scale: usize) -> Result<Film, String> {
        let (across, down) = (width * scale, height * scale);
        // Baseline gives one picture out for each one in, and every phone's chip plays it.
        let mut config = EncoderConfig::baseline(across, down);
        config.level_idc = 40;
        config.qp = QP;
        config.gop_size = 250;
        config.min_keyint = 250;
        config.framerate = 60.0;
        let encoder = Encoder::new(config).map_err(|error| format!("{error:?}"))?;
        Ok(Film {
            dots: width,
            scale,
            encoder,
            frame: YuvFrame::black(across, down),
            settings: Default::default(),
            pictures: Vec::new(),
            whole: Vec::new(),
        })
    }

    pub(super) fn add(&mut self, dots: &[[u8; 3]]) {
        let (s, half) = (self.scale, self.scale / 2);
        let wide = self.dots * s;
        for (row, line) in dots.chunks(self.dots).enumerate() {
            let (y_at, c_at) = (row * s * wide, row * half * wide / 2);
            for (x, &dot) in line.iter().enumerate() {
                let [y, u, v] = yuv(dot);
                self.frame.y[y_at + x * s..][..s].fill(y);
                self.frame.u[c_at + x * half..][..half].fill(u);
                self.frame.v[c_at + x * half..][..half].fill(v);
            }
            (1..s).for_each(|k| self.frame.y.copy_within(y_at..y_at + wide, y_at + k * wide));
            for plane in [&mut self.frame.u, &mut self.frame.v] {
                let line = c_at..c_at + wide / 2;
                (1..half).for_each(|k| plane.copy_within(line.clone(), c_at + k * wide / 2));
            }
        }
        let stream = self.encoder.encode(&self.frame);
        let mut picture = Vec::new();
        for unit in units(&stream) {
            match unit[0] & 31 {
                7 => self.settings[0] = unit.to_vec(),
                8 => self.settings[1] = unit.to_vec(),
                kind => {
                    if kind == 5 && self.whole.last() != Some(&(self.pictures.len() as u32 + 1)) {
                        self.whole.push(self.pictures.len() as u32 + 1);
                    }
                    picture.extend((unit.len() as u32).to_be_bytes());
                    picture.extend(unit);
                }
            }
        }
        self.pictures.push(picture);
    }

    /// The file, where picture `k` shows from `ms[k]` to `ms[k + 1]`.
    pub(super) fn file(&self, ms: &[u64]) -> Vec<u8> {
        let head = boxed(b"ftyp", &[b"isom\0\0\x02\0isomiso2avc1mp41"]);
        // The place of the pictures is a number of one size, so the second index is as long.
        let index = self.index(ms, 0).len();
        let at = head.len() + index + 8;
        let mut out = head;
        out.extend(self.index(ms, at as u32));
        let pictures: Vec<&[u8]> = self.pictures.iter().map(Vec::as_slice).collect();
        out.extend(boxed(b"mdat", &pictures));
        out
    }

    fn index(&self, ms: &[u64], at: u32) -> Vec<u8> {
        const SQUARE: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];
        let config = self.encoder.config();
        let (wide, high) = (config.width as u32, config.height as u32);
        let length = *ms.last().expect("a film ends") as u32;
        let table = |rows: Vec<u32>, each: usize| {
            let count = (rows.len() / each) as u32;
            words(&[&[0, count], rows.as_slice()].concat())
        };
        let [sps, pps] = &self.settings;
        let sized = |unit: &[u8]| [&(unit.len() as u16).to_be_bytes(), unit].concat();
        let avcc = [
            &[1, sps[1], sps[2], sps[3], 0xff, 0xe1],
            &sized(sps)[..],
            &[1],
            &sized(pps),
        ];
        // BT.709 colours, 16 to 235, as `yuv` makes them.
        let colr = boxed(b"colr", &[b"nclx\0\x01\0\x01\0\x01\0"]);
        let mut avc1 = vec![0; 78];
        avc1[7] = 1;
        avc1[24..28].copy_from_slice(&(wide << 16 | high).to_be_bytes());
        avc1[28..36].copy_from_slice(&[0, 0x48, 0, 0, 0, 0x48, 0, 0]);
        avc1[41] = 1;
        avc1[75] = 24;
        avc1[76..78].copy_from_slice(&[0xff, 0xff]);
        let avc1 = boxed(b"avc1", &[&avc1, &boxed(b"avcC", &[&avcc.concat()]), &colr]);
        let spans = ms
            .windows(2)
            .flat_map(|span| [1, (span[1] - span[0]) as u32]);
        let sizes = self.pictures.iter().map(|picture| picture.len() as u32);
        let count = self.pictures.len() as u32;
        let stbl = boxed(
            b"stbl",
            &[
                &boxed(b"stsd", &[&words(&[0, 1]), &avc1]),
                &boxed(b"stts", &[&table(spans.collect(), 2)]),
                &boxed(b"stss", &[&table(self.whole.clone(), 1)]),
                &boxed(b"stsc", &[&table(vec![1, count, 1], 3)]),
                &boxed(
                    b"stsz",
                    &[&words(&[0, 0, count]), &words(&sizes.collect::<Vec<_>>())],
                ),
                &boxed(b"stco", &[&table(vec![at], 1)]),
            ],
        );
        let dref = boxed(
            b"dref",
            &[&words(&[0, 1]), &boxed(b"url ", &[&words(&[1])])],
        );
        let minf = boxed(
            b"minf",
            &[
                &boxed(b"vmhd", &[&words(&[1, 0, 0])]),
                &boxed(b"dinf", &[&dref]),
                &stbl,
            ],
        );
        let hdlr = boxed(b"hdlr", &[&words(&[0, 0]), b"vide", &[0; 12], b"screen\0"]);
        // 0x55c4 is the language `und`, none.
        let mdhd = boxed(b"mdhd", &[&words(&[0, 0, 0, 1000, length, 0x55c4_0000])]);
        let mdia = boxed(b"mdia", &[&mdhd, &hdlr, &minf]);
        let tkhd = [
            &[3, 0, 0, 1, 0, length, 0, 0, 0, 0][..],
            &SQUARE,
            &[wide << 16, high << 16],
        ];
        let trak = boxed(
            b"trak",
            &[&boxed(b"tkhd", &[&words(&tkhd.concat())]), &mdia],
        );
        let mvhd = [
            &[0, 0, 0, 1000, length, 0x10000, 0x0100_0000, 0, 0][..],
            &SQUARE,
            &[0, 0, 0, 0, 0, 0, 2],
        ];
        boxed(
            b"moov",
            &[&boxed(b"mvhd", &[&words(&mvhd.concat())]), &trak],
        )
    }
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let length = 8 + parts.iter().map(|part| part.len()).sum::<usize>();
    let mut out = (length as u32).to_be_bytes().to_vec();
    out.extend(kind);
    parts.iter().for_each(|part| out.extend(*part));
    out
}

/// The units of an Annex B stream, each after a start code of `0 0 1` or `0 0 0 1`.
fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts: Vec<usize> = (0..stream.len().saturating_sub(2))
        .filter(|&k| stream[k..k + 3] == [0, 0, 1])
        .map(|k| k + 3)
        .collect();
    let ends = starts.iter().skip(1).map(|start| start - 3);
    let ends: Vec<usize> = ends.chain([stream.len()]).collect();
    starts.into_iter().zip(ends).map(|(start, end)| {
        let unit = &stream[start..end];
        let length = unit
            .iter()
            .rposition(|&byte| byte != 0)
            .map_or(0, |last| last + 1);
        &unit[..length]
    })
}

/// BT.709, luma 16 to 235 and colour 16 to 240, to the nearest step.
fn yuv([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    let y = 11966 * r + 40254 * g + 4064 * b;
    let u = -6596 * r - 22189 * g + 28785 * b;
    let v = 28785 * r - 26145 * g - 2640 * b;
    let near = |value: i32, zero: i32| ((value + 32768 >> 16) + zero) as u8;
    [near(y, 16), near(u, 128), near(v, 128)]
}

#[cfg(test)]
mod tests {
    use super::{Film, units, yuv};

    #[test]
    fn a_video_holds_each_picture_for_its_time() {
        let mut film = Film::new(16, 8, 6).unwrap();
        for dot in [0, 255, 0] {
            film.add(&[[dot; 3]; 128]);
        }
        let file = film.file(&[0, 25, 1000, 1500]);
        let at = file.windows(4).position(|kind| kind == b"stts").unwrap();
        let word = |k: usize| u32::from_be_bytes(file[at + 4 * k..][..4].try_into().unwrap());
        assert_eq!([2, 3, 4, 5, 6, 7, 8].map(word), [3, 1, 25, 1, 975, 1, 500]);
        let place = file.windows(4).position(|kind| kind == b"stco").unwrap();
        let place = u32::from_be_bytes(file[place + 12..][..4].try_into().unwrap()) as usize;
        assert_eq!(&file[place - 4..place], b"mdat");
        assert!(file[place..].starts_with(&film.pictures[0]));
    }

    #[test]
    fn a_stream_splits_at_its_start_codes_and_white_is_235() {
        let stream = [0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x65, 7];
        assert_eq!(
            units(&stream).collect::<Vec<_>>(),
            [&[0x67, 9][..], &[0x65, 7]]
        );
        assert_eq!(
            [yuv([0; 3]), yuv([255; 3])],
            [[16, 128, 128], [235, 128, 128]]
        );
        assert_eq!(yuv([255, 0, 0]), [63, 102, 240]);
    }
}
