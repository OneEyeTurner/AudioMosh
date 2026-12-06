//! Throwaway OpenH264 (built from source by the `openh264` crate) encode bench. Not part of the repo.
use openh264::OpenH264API;
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, RateControlMode, UsageType};
use openh264::formats::YUVSlices;
use std::io::Write;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, w, h, bps, usage, threads, out) = (
        &a[1], a[2].parse::<usize>().unwrap(), a[3].parse::<usize>().unwrap(),
        a[4].parse::<u32>().unwrap(), a[5].as_str(), a[6].parse::<u16>().unwrap(), &a[7],
    );
    let data = std::fs::read(path).unwrap();
    let fsz = w * h * 3 / 2;
    let n = data.len() / fsz;
    let cfg = EncoderConfig::new()
        .bitrate(BitRate::from_bps(bps))
        .max_frame_rate(FrameRate::from_hz(30.0))
        .rate_control_mode(RateControlMode::Bitrate)
        .usage_type(if usage == "screen" { UsageType::ScreenContentRealTime } else { UsageType::CameraVideoRealTime })
        .intra_frame_period(IntraFramePeriod::from_num_frames(60))
        .skip_frames(false)
        .num_threads(threads);
    let mut enc = Encoder::with_api_config(OpenH264API::from_source(), cfg).unwrap();
    let mut f = std::fs::File::create(out).unwrap();
    let mut total = 0usize;
    let mut busy = 0f64;
    for i in 0..n {
        let fr = &data[i * fsz..(i + 1) * fsz];
        let (y, rest) = fr.split_at(w * h);
        let (u, v) = rest.split_at(w * h / 4);
        let src = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let t = Instant::now();
        let bs = enc.encode(&src).unwrap();
        let bytes = bs.to_vec();
        busy += t.elapsed().as_secs_f64();
        total += bytes.len();
        f.write_all(&bytes).unwrap();
    }
    let secs = n as f64 / 30.0;
    println!("frames={n} enc_fps={:.1} kbps={:.0}", n as f64 / busy, total as f64 * 8.0 / secs / 1000.0);
}
