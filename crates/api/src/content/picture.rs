//! The picture of a signature or a thumbprint. It is looked at before it is kept, because nobody can sign again years later.

use crate::error::{AppError, Result};
use png::{ColorType, Decoder, Limits, Transformations};
use std::io::Cursor;

pub const MOST_BYTES: usize = 1024 * 1024;
const LONGEST_SIDE: u32 = 4096;
const MOST_PIXELS: u64 = 8_000_000;
const DECODER_MEMORY: usize = 64 * 1024 * 1024;

/// Brightness from 0 to 255. Lighter than this is hardly seen on paper.
const FAINT: u8 = 205;
/// How much darker than its ground a stroke has to be, for a photograph of a print on grey paper.
const CONTRAST: u8 = 50;
const FEWEST_DARK: usize = 30;
/// A stroke goes through this many rows or columns, or through a fortieth of the longer side. A dot does not.
const SHORTEST_STROKE: usize = 12;

fn unreadable() -> AppError {
    AppError::bad("signature_unreadable", "The picture of the signature cannot be read. It must be a plain PNG image of at most 1 MB.")
}
fn invisible() -> AppError {
    AppError::bad("signature_not_visible", "No signature can be seen in the picture. Please sign again.")
}

/// The size, when the file is a chain of chunks from the signature to IEND with nothing behind it and only one picture.
fn outline(data: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    if data.len() > MOST_BYTES || !data.starts_with(b"\x89PNG\r\n\x1a\n") || data.get(12..16)? != b"IHDR" {
        return None;
    }
    let mut at = 8;
    loop {
        let (length, name) = (number(at)? as usize, data.get(at + 4..at + 8)?);
        at = at.checked_add(length)?.checked_add(12)?;
        match name {
            b"acTL" | b"fcTL" | b"fdAT" => return None,
            b"IEND" => break,
            _ => {}
        }
    }
    (at == data.len()).then_some((number(16)?, number(20)?))
}

/// Brightness of every pixel as it would be on white paper, and the width of a row.
fn on_paper(data: &[u8]) -> Option<(Vec<u8>, usize)> {
    let (width, height) = outline(data)?;
    if width == 0 || height == 0 || width.max(height) > LONGEST_SIDE || width as u64 * height as u64 > MOST_PIXELS {
        return None;
    }
    let mut decoder = Decoder::new_with_limits(Cursor::new(data), Limits { bytes: DECODER_MEMORY });
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    let channels = match info.color_type {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return None,
    };
    let bright = |p: &[u8]| {
        let grey = if channels < 3 { p[0] as u32 } else { (299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32) / 1000 };
        let alpha = if channels % 2 == 0 { p[channels - 1] as u32 } else { 255 };
        ((grey * alpha + 255 * (255 - alpha)) / 255) as u8
    };
    let out: Vec<u8> = pixels.get(..info.buffer_size())?.chunks_exact(channels).map(bright).collect();
    (out.len() == width as usize * height as usize).then_some((out, width as usize))
}

/// Refuses what cannot be decoded, and what shows nothing that a reader of the printed statement would see.
pub fn check(data: &[u8]) -> Result<()> {
    let (pixels, width) = on_paper(data).ok_or_else(unreadable)?;
    let mut levels = [0usize; 256];
    pixels.iter().for_each(|p| levels[*p as usize] += 1);
    // The ground is the brightness that only one pixel in a hundred exceeds.
    let mut above = 0;
    let ground = (0..=255u8).rev().find(|l| {
        above += levels[*l as usize];
        above * 100 > pixels.len()
    });
    let dark = ground.unwrap_or(0).saturating_sub(CONTRAST).min(FAINT);
    let (mut rows, mut columns, mut count) = (0, vec![false; width], 0);
    for row in pixels.chunks_exact(width) {
        let mut any = false;
        for (x, _) in row.iter().enumerate().filter(|(_, p)| **p < dark) {
            (any, columns[x]) = (true, true);
            count += 1;
        }
        rows += any as usize;
    }
    let extent = rows.max(columns.iter().filter(|c| **c).count());
    let needed = SHORTEST_STROKE.max(width.max(pixels.len() / width) / 40);
    if count >= FEWEST_DARK && extent >= needed { Ok(()) } else { Err(invisible()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Dot = [u8; 4];
    const WHITE: Dot = [255, 255, 255, 255];
    const INK: Dot = [16, 32, 77, 255];
    fn picture(width: u32, height: u32, color: impl Fn(u32, u32) -> Dot, frames: u32) -> Vec<u8> {
        let mut out = vec![];
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if frames > 1 {
            encoder.set_animated(frames, 0).unwrap();
        }
        let mut writer = encoder.write_header().unwrap();
        let data: Vec<u8> = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| color(x, y)).collect();
        for _ in 0..frames {
            writer.write_image_data(&data).unwrap();
        }
        writer.finish().unwrap();
        out
    }
    /// A slanting line of this width.
    fn stroke(ink: Dot, ground: Dot) -> Vec<u8> {
        picture(600, 200, |x, y| if (100..400).contains(&x) && y.abs_diff(x / 3) < 2 { ink } else { ground }, 1)
    }
    fn code(data: &[u8]) -> &'static str {
        check(data).map_or_else(|e| e.code, |_| "ok")
    }

    #[test]
    fn only_what_can_be_seen_is_a_signature() {
        const CLEAR: Dot = [0, 0, 0, 0];
        for (ink, ground) in [(INK, WHITE), (INK, CLEAR), ([90, 90, 90, 255], [170, 165, 160, 255])] {
            assert_eq!(code(&stroke(ink, ground)), "ok", "{ink:?} on {ground:?}");
        }
        for (ink, ground) in
            [(WHITE, WHITE), (WHITE, CLEAR), ([240, 240, 240, 255], WHITE), ([0, 0, 0, 8], WHITE), (INK, INK), (WHITE, INK)]
        {
            assert_eq!(code(&stroke(ink, ground)), "signature_not_visible", "{ink:?} on {ground:?}");
        }
        let dots = |x: u32, y: u32| if y.abs_diff(100) < 5 && (x.abs_diff(50) < 4 || x.abs_diff(500) < 4) { INK } else { WHITE };
        assert_eq!(code(&picture(600, 200, dots, 1)), "signature_not_visible");
        assert_eq!(code(&picture(1, 1, |_, _| INK, 1)), "signature_not_visible");
    }

    #[test]
    fn what_cannot_be_decoded_is_refused() {
        let good = stroke(INK, WHITE);
        let mut damaged = good.clone();
        damaged[good.len() / 2] ^= 0x55;
        let mut large = good.clone();
        large[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        let more = [&good[..], b"more"].concat();
        let moving = picture(600, 200, |x, y| if x.abs_diff(y) < 3 { INK } else { WHITE }, 2);
        for (name, data) in
            [("cut", &good[..good.len() / 2]), ("damaged", &damaged), ("large", &large), ("more", &more), ("moving", &moving)]
        {
            assert_eq!(code(data), "signature_unreadable", "{name}");
        }
        for data in [&b""[..], b"\x89PNG\r\n\x1a\n", &good[..40], b"GIF89a"] {
            assert_eq!(code(data), "signature_unreadable");
        }
    }
}
