//! Album art in and out of the room's one format: a baseline JPEG of at most 128 × 128 pixels
//! and 24 KiB (`mosh_core::playing::check`).
//!
//! The sharer [`encode`]s whatever its player handed over. A receiver [`reencode`]s what a peer
//! sent before any image decoder of the platform reads it. Both decode with the pure Rust `image`
//! crate under explicit limits. A favorite keeps a [`cover`] of the art, a small square JPEG.
//! [`fetch`] takes art from an `https` URL that the sharer's own player named, never one a peer
//! sent.

use std::io::Cursor;
use std::time::Duration;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use mosh_core::playing::{Art, MAX_ART_BYTES, MAX_ART_SIDE, jpeg_size};

/// The largest source image the sharer decodes, in pixels a side. A player's art is rarely over
/// 1000.
const MAX_SOURCE_SIDE: u32 = 4096;
/// Memory one decode may take.
const MAX_DECODE_ALLOC: u64 = 96 * 1024 * 1024;
/// JPEG qualities to try, best first, until the art fits [`MAX_ART_BYTES`].
const QUALITIES: [u8; 6] = [85, 75, 65, 55, 45, 40];
/// A favorite's cover is this many pixels a side.
pub const COVER_SIDE: u16 = 64;
/// The most bytes a cover file may hold.
pub const MAX_COVER_BYTES: usize = 4 * 1024;
/// JPEG qualities to try, best first, until the cover fits [`MAX_COVER_BYTES`].
const COVER_QUALITIES: [u8; 4] = [80, 70, 60, 50];
/// The most an art download may bring.
pub const MAX_FETCH_BYTES: usize = 2 * 1024 * 1024;
/// An art download that takes longer, redirects included, is given up on.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIRECTS: usize = 5;

fn decode(bytes: &[u8], max_side: u32, formats: &[ImageFormat]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !formats.contains(&reader.format()?) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    reader.decode().ok()
}

/// The image scaled down, if it must be, to fit [`MAX_ART_SIDE`] a side, as a JPEG that passes
/// `check`. `None` when it is not one of the formats the sharer reads, or will not fit.
fn to_art(img: DynamicImage) -> Option<Art> {
    let side = u32::from(MAX_ART_SIDE);
    let img = if img.width() > side || img.height() > side {
        img.resize(side, side, FilterType::Triangle)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    for quality in QUALITIES {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&rgb)
            .ok()?;
        if out.len() <= MAX_ART_BYTES && jpeg_size(&out).is_some() {
            return Some(Art(out));
        }
    }
    None
}

/// Art for the room from an image a local player handed over: a JPEG, PNG or WebP of at most
/// 4096 pixels a side. CPU-bound: callers on an async runtime use a blocking thread.
pub fn encode(bytes: &[u8]) -> Option<Art> {
    let formats = [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP];
    to_art(decode(bytes, MAX_SOURCE_SIDE, &formats)?)
}

/// Art a peer sent, decoded as a JPEG of at most [`MAX_ART_SIDE`] pixels a side and encoded
/// again by AudioMosh, so the platform's image decoders only ever read JPEGs it wrote. `None`
/// when it does not decode within those limits.
pub fn reencode(art: &Art) -> Option<Art> {
    to_art(decode(
        &art.0,
        u32::from(MAX_ART_SIDE),
        &[ImageFormat::Jpeg],
    )?)
}

/// A favorite's cover from room art: the art cut to a centred square, scaled to [`COVER_SIDE`]
/// with Lanczos3 and encoded again by AudioMosh as a JPEG of at most [`MAX_COVER_BYTES`]. It
/// decodes with the limits [`reencode`] uses. `None` when the art does not decode, or no quality
/// fits.
pub fn cover(art: &Art) -> Option<Vec<u8>> {
    let side = u32::from(COVER_SIDE);
    let img = decode(&art.0, u32::from(MAX_ART_SIDE), &[ImageFormat::Jpeg])?
        .resize_to_fill(side, side, FilterType::Lanczos3)
        .to_rgb8();
    COVER_QUALITIES.iter().find_map(|&quality| {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&img)
            .ok()?;
        (out.len() <= MAX_COVER_BYTES).then_some(out)
    })
}

/// Whether `bytes` are a cover this build could have written: at most [`MAX_COVER_BYTES`] and a
/// JPEG of [`COVER_SIDE`] pixels a side. The cover folder keeps nothing else.
pub fn is_cover(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_COVER_BYTES && jpeg_size(bytes) == Some((COVER_SIDE, COVER_SIDE))
}

/// Follows a redirect only to `https`, at most [`MAX_REDIRECTS`] times.
fn redirect(attempt: reqwest::redirect::Attempt<'_>) -> reqwest::redirect::Action {
    if attempt.previous().len() > MAX_REDIRECTS {
        attempt.error("too many redirects")
    } else if attempt.url().scheme() != "https" {
        attempt.error("art redirected away from https")
    } else {
        attempt.follow()
    }
}

/// An `https` URL with a host and no user name or password.
fn art_url(url: &str) -> Option<url::Url> {
    let u = url::Url::parse(url).ok()?;
    let ok = u.scheme() == "https"
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.username().is_empty()
        && u.password().is_none();
    ok.then_some(u)
}

/// The bytes at an `https` URL that this machine's own player named: at most
/// [`MAX_FETCH_BYTES`], within [`FETCH_TIMEOUT`], redirects only to `https`. Errors never quote
/// the URL.
pub async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let url = art_url(url).ok_or("art is fetched only from https")?;
    let client = crate::fetch::http::tls_client(true, reqwest::redirect::Policy::custom(redirect))?;
    let get = async {
        let mut resp = client
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(crate::fetch::http::net_text)?;
        if resp
            .content_length()
            .is_some_and(|n| n > MAX_FETCH_BYTES as u64)
        {
            return Err("the art is too large".to_owned());
        }
        let mut out = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(crate::fetch::http::net_text)? {
            if out.len() + chunk.len() > MAX_FETCH_BYTES {
                return Err("the art is too large".to_owned());
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    };
    tokio::time::timeout(FETCH_TIMEOUT, get)
        .await
        .map_err(|_| "the art took too long".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgb, RgbImage};

    fn picture(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            Rgb([
                (x * 7 % 256) as u8,
                (y * 13 % 256) as u8,
                ((x ^ y) % 256) as u8,
            ])
        })
    }

    fn png(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                img,
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        out
    }

    fn jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(img)
            .unwrap();
        out
    }

    fn passes(art: &Art) -> (u16, u16) {
        let p = mosh_core::playing::Playing {
            title: "t".into(),
            artist: String::new(),
            art: Some(art.clone()),
            paused: false,
        };
        assert_eq!(mosh_core::playing::check(&p), Ok(()));
        jpeg_size(&art.0).unwrap()
    }

    #[test]
    fn big_art_is_scaled_to_fit_and_keeps_its_shape() {
        assert_eq!(
            passes(&encode(&png(&picture(640, 640))).unwrap()),
            (128, 128)
        );
        assert_eq!(
            passes(&encode(&jpeg(&picture(1000, 500), 90)).unwrap()),
            (128, 64)
        );
        // Small art keeps its size.
        assert_eq!(passes(&encode(&png(&picture(60, 40))).unwrap()), (60, 40));
    }

    #[test]
    fn noisy_art_steps_down_in_quality_until_it_fits() {
        // Noise compresses badly: at quality 85 a 128 × 128 of it is over 24 KiB.
        let mut seed = 1u32;
        let noise = RgbImage::from_fn(128, 128, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let b = seed.to_be_bytes();
            Rgb([b[0], b[1], b[2]])
        });
        assert!(jpeg(&noise, 85).len() > MAX_ART_BYTES);
        let art = encode(&png(&noise)).unwrap();
        assert!(art.0.len() <= MAX_ART_BYTES);
        passes(&art);
    }

    #[test]
    fn what_is_not_an_image_or_too_big_to_decode_is_no_art() {
        for junk in [
            &b""[..],
            b"https://i.scdn.co/image/ab67",
            b"GIF89a\x01\x00\x01\x00",
            b"\xFF\xD8\xFF\xE0garbage",
        ] {
            assert_eq!(encode(junk), None);
        }
        // A PNG header that claims 100000 × 100000 pixels.
        let mut huge = png(&picture(1, 1));
        huge[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        huge[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        assert_eq!(encode(&huge), None);
    }

    #[test]
    fn a_receiver_reencodes_only_small_jpegs() {
        let art = Art(jpeg(&picture(128, 96), 80));
        let again = reencode(&art).unwrap();
        assert_eq!(passes(&again), (128, 96));
        assert_ne!(again.0, art.0, "AudioMosh's own encoding");
        // A PNG, and a JPEG larger than the room allows, are refused.
        assert_eq!(reencode(&Art(png(&picture(64, 64)))), None);
        assert_eq!(reencode(&Art(jpeg(&picture(129, 64), 80))), None);
        assert_eq!(reencode(&Art(b"\xFF\xD8\xFF\xD9".to_vec())), None);
    }

    #[test]
    fn a_cover_is_a_small_square_jpeg_whatever_the_art_shape() {
        for (w, h) in [(128, 128), (128, 72), (40, 90)] {
            let art = Art(jpeg(&picture(w, h), 85));
            let cover = cover(&art).unwrap();
            assert_eq!(jpeg_size(&cover), Some((64, 64)), "{w}x{h}");
            assert!(cover.len() <= MAX_COVER_BYTES, "{w}x{h}: {}", cover.len());
            assert!(is_cover(&cover));
        }
    }

    #[test]
    fn what_is_not_room_art_makes_no_cover() {
        assert_eq!(cover(&Art(png(&picture(64, 64)))), None, "a PNG");
        assert_eq!(cover(&Art(b"\xFF\xD8\xFF\xE0garbage".to_vec())), None);
        assert_eq!(cover(&Art(Vec::new())), None);
        assert_eq!(cover(&Art(jpeg(&picture(129, 64), 80))), None, "too wide");
    }

    #[test]
    fn only_a_small_64_px_jpeg_is_a_cover() {
        let good = jpeg(&picture(64, 64), 50);
        assert!(good.len() <= MAX_COVER_BYTES && is_cover(&good));
        assert!(!is_cover(&jpeg(&picture(128, 128), 50)), "128 px");
        assert!(!is_cover(&jpeg(&picture(64, 48), 50)), "not square");
        let mut padded = good.clone();
        padded.resize(MAX_COVER_BYTES + 1, 0);
        assert!(!is_cover(&padded), "over the cap");
        assert!(!is_cover(&png(&picture(64, 64))), "a PNG");
        assert!(!is_cover(b"garbage") && !is_cover(b""));
    }

    #[test]
    fn only_plain_https_urls_are_fetched() {
        assert!(art_url("https://i.scdn.co/image/ab67616d").is_some());
        for no in [
            "http://i.scdn.co/image/ab67",
            "file:///home/ada/cover.jpg",
            "https://user:pw@example.com/a.jpg",
            "https://user@example.com/a.jpg",
            "ftp://example.com/a.jpg",
            "data:image/png;base64,iVBORw0KGgo=",
            "/home/ada/cover.jpg",
            "",
        ] {
            assert!(art_url(no).is_none(), "{no}");
        }
    }

    #[tokio::test]
    async fn a_url_that_is_not_https_is_refused_before_any_request() {
        assert!(fetch("http://127.0.0.1:9/a.jpg").await.is_err());
        assert!(fetch("file:///etc/passwd").await.is_err());
    }
}
