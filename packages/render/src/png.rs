//! A PNG of 8-bit RGBA, written as RGB when every pixel is opaque. Each row takes the filter
//! that leaves the smallest sum of bytes, and zlib compresses the whole at one fixed level, so
//! the same pixels give the same bytes.

/// The PNG of `width` by `height` straight-alpha pixels, four bytes each, rows top to bottom.
pub(crate) fn encode(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), width * height * 4);
    let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let channels = if opaque { 3 } else { 4 };
    let row = width * channels;
    let mut raw = Vec::with_capacity((row + 1) * height);
    let mut prev = vec![0u8; row];
    let mut line = vec![0u8; row];
    let mut trial = vec![0u8; row];
    let mut best = vec![0u8; row];
    for y in 0..height {
        for x in 0..width {
            let p = &rgba[(y * width + x) * 4..][..4];
            line[x * channels..][..channels].copy_from_slice(&p[..channels]);
        }
        let mut chosen = (u64::MAX, 0u8);
        for kind in 0..5u8 {
            filter(kind, &line, &prev, channels, &mut trial);
            let cost: u64 = trial
                .iter()
                .map(|&b| u64::from((b as i8).unsigned_abs()))
                .sum();
            if cost < chosen.0 {
                chosen = (cost, kind);
                best.copy_from_slice(&trial);
            }
        }
        raw.push(chosen.1);
        raw.extend_from_slice(&best);
        std::mem::swap(&mut prev, &mut line);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, if opaque { 2 } else { 6 }, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(
        &mut out,
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9),
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

fn filter(kind: u8, line: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    for i in 0..line.len() {
        let a = if i >= bpp { line[i - bpp] } else { 0 };
        let b = prev[i];
        let c = if i >= bpp { prev[i - bpp] } else { 0 };
        let predict = match kind {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            _ => paeth(a, b, c),
        };
        out[i] = line[i].wrapping_sub(predict);
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Undoes the filters, to check the encoder round-trips.
    fn decode(png: &[u8]) -> (usize, usize, usize, Vec<u8>) {
        let mut at = 8;
        let (mut w, mut h, mut channels, mut data) = (0, 0, 0, Vec::new());
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let kind = &png[at + 4..at + 8];
            let body = &png[at + 8..at + 8 + len];
            match kind {
                b"IHDR" => {
                    w = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                    h = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                    channels = if body[9] == 6 { 4 } else { 3 };
                }
                b"IDAT" => data.extend_from_slice(body),
                _ => {}
            }
            at += 12 + len;
        }
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&data).unwrap();
        let row = w * channels;
        let mut out = Vec::new();
        let mut prev = vec![0u8; row];
        for y in 0..h {
            let kind = raw[y * (row + 1)];
            let mut line = raw[y * (row + 1) + 1..][..row].to_vec();
            for i in 0..row {
                let a = if i >= channels { line[i - channels] } else { 0 };
                let (b, c) = (prev[i], if i >= channels { prev[i - channels] } else { 0 });
                let p = match kind {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                line[i] = line[i].wrapping_add(p);
            }
            out.extend_from_slice(&line);
            prev = line;
        }
        (w, h, channels, out)
    }

    #[test]
    fn it_round_trips_with_alpha_and_without() {
        let (w, h) = (7, 5);
        let mut px: Vec<u8> = (0..w * h * 4).map(|i| (i * 37 % 251) as u8).collect();
        let (_, _, channels, back) = decode(&encode(w, h, &px));
        assert_eq!((channels, back), (4, px.clone()));
        for p in px.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        let (dw, dh, channels, back) = decode(&encode(w, h, &px));
        let rgb: Vec<u8> = px
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        assert_eq!((dw, dh, channels, back), (w, h, 3, rgb));
    }
}
