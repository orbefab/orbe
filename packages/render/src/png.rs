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
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 5),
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

pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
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
