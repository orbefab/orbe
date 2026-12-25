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
    // The row and the one above it, each after one pixel of zeros, which is what the filters
    // take to stand left of the first.
    let mut prev = vec![0u8; channels + row];
    let mut line = vec![0u8; channels + row];
    let mut trial = vec![0u8; row];
    let mut best = vec![0u8; row];
    for y in 0..height {
        let pixels = &rgba[y * width * 4..][..width * 4];
        for (to, p) in line[channels..]
            .chunks_exact_mut(channels)
            .zip(pixels.as_chunks::<4>().0)
        {
            to.copy_from_slice(&p[..channels]);
        }
        let mut chosen = (u32::MAX, 0u8);
        for kind in 0..5u8 {
            filter(kind, &line, &prev, channels, &mut trial);
            let cost: u32 = trial
                .iter()
                .map(|&b| u32::from((b as i8).unsigned_abs()))
                .sum();
            if cost < chosen.0 {
                chosen = (cost, kind);
                std::mem::swap(&mut best, &mut trial);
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

/// `line` and `prev` as `encode` holds them, after `bpp` zeros, filtered as `kind` into `out`.
/// Each kind is a loop of its own, which the compiler turns into one over many bytes at once.
fn filter(kind: u8, line: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    fn each(
        line: &[u8],
        prev: &[u8],
        bpp: usize,
        out: &mut [u8],
        predict: impl Fn(u8, u8, u8) -> u8,
    ) {
        let n = out.len();
        let (x, a) = (&line[bpp..][..n], &line[..n]);
        let (b, c) = (&prev[bpp..][..n], &prev[..n]);
        for i in 0..n {
            out[i] = x[i].wrapping_sub(predict(a[i], b[i], c[i]));
        }
    }
    match kind {
        0 => out.copy_from_slice(&line[bpp..]),
        1 => each(line, prev, bpp, out, |a, _, _| a),
        2 => each(line, prev, bpp, out, |_, b, _| b),
        3 => each(line, prev, bpp, out, |a, b, _| {
            ((u16::from(a) + u16::from(b)) / 2) as u8
        }),
        _ => each(line, prev, bpp, out, paeth),
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (wa, wb, wc) = (i16::from(a), i16::from(b), i16::from(c));
    // How far each of the three lies from `a + b - c`.
    let (pa, pb, pc) = ((wb - wc).abs(), (wa - wc).abs(), (wa + wb - 2 * wc).abs());
    if (pa <= pb) & (pa <= pc) {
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
