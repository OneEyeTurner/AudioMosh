//! Measures favorite thumbnails made the way the build would make them: the sharer's art
//! (`mosh_engine::playing::art::encode`, a JPEG of at most 128 px and 24 KiB), the receiver's
//! re-encode, then a square thumbnail at each size and quality. Prints one TSV row per image,
//! size and encoding, and writes every thumbnail to `out/` to look at.
//!
//! cargo run --release -- <out dir> <image>...

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageEncoder, ImageReader};

const MAX_ART_SIDE: u32 = 128;
const MAX_ART_BYTES: usize = 24 * 1024;
const ART_QUALITIES: [u8; 6] = [85, 75, 65, 55, 45, 40];

fn jpeg(img: &DynamicImage, q: u8) -> Vec<u8> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, q)
        .encode_image(&img.to_rgb8())
        .unwrap();
    out
}

/// The room's art, as `art::to_art` makes it.
fn to_art(img: DynamicImage) -> Vec<u8> {
    let img = if img.width() > MAX_ART_SIDE || img.height() > MAX_ART_SIDE {
        img.resize(MAX_ART_SIDE, MAX_ART_SIDE, FilterType::Triangle)
    } else {
        img
    };
    ART_QUALITIES
        .iter()
        .map(|&q| jpeg(&img, q))
        .find(|b| b.len() <= MAX_ART_BYTES)
        .unwrap()
}

fn decode(b: &[u8]) -> DynamicImage {
    ImageReader::new(Cursor::new(b))
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out_dir = args.next().expect("out dir");
    std::fs::create_dir_all(&out_dir).unwrap();
    println!("image\tart_bytes\tside\tencoding\tbytes");
    for path in args {
        let name = std::path::Path::new(&path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let sent = to_art(decode(&std::fs::read(&path).unwrap()));
        let held = to_art(decode(&sent)); // the receiver's `reencode`
        let art = decode(&held);
        for side in [48u32, 64, 96, 128] {
            let thumb = art.resize_to_fill(side, side, FilterType::Lanczos3);
            for q in [85u8, 80, 75, 70, 65, 60, 50] {
                let b = jpeg(&thumb, q);
                println!("{name}\t{}\t{side}\tjpeg q{q}\t{}", held.len(), b.len());
                std::fs::write(format!("{out_dir}/{name}-{side}-q{q}.jpg"), &b).unwrap();
            }
            let mut w = Vec::new();
            WebPEncoder::new_lossless(&mut w)
                .write_image(
                    thumb.to_rgb8().as_raw(),
                    side,
                    side,
                    image::ExtendedColorType::Rgb8,
                )
                .unwrap();
            println!("{name}\t{}\t{side}\twebp lossless\t{}", held.len(), w.len());
            std::fs::write(format!("{out_dir}/{name}-{side}-lossless.webp"), &w).unwrap();
        }
    }
}
