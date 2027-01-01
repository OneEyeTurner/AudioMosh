// Throwaway prototype: dump what capture::open delivers for one app as raw f32 stereo 48 kHz.
use mosh_audio::capture::{self, CaptureTarget};
use std::io::Write;
fn main() {
    let mut a = std::env::args().skip(1);
    let (app, path, secs) = (a.next().unwrap(), a.next().unwrap(), a.next().unwrap().parse::<u64>().unwrap());
    let mut cap = capture::open(CaptureTarget::Apps(vec![capture::AppMatch::Binary(app)])).unwrap();
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut buf = Vec::new();
    while std::time::Instant::now() < end {
        buf.clear();
        cap.read(&mut buf);
        for s in &buf { f.write_all(&s.to_le_bytes()).unwrap(); }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
