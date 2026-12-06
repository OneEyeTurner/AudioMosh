# Video spike benches (throwaway)

This branch holds the measurement code behind `docs/design/video.md`. It never merges into `main`. Delete the branch once the design is settled.

Every result here was measured on 2026-12-06 on a cloud VM: 4 vCPUs (Intel Xeon at 2.1 GHz), Ubuntu 24.04, no GPU, no sound device.

## encoders/

`bench.sh` encodes 300 raw frames at a 30 fps target, at 720p and 1080p. It uses ffmpeg 6.1.1's x264, libvpx (VP8) and SVT-AV1 on three sources:

- `testsrc2`
- a scrolling document
- the Sintel trailer

It writes `results.csv`, with wall-clock speed, bitrate and luma PSNR. Put the trailer and `text.txt` beside the script; the comments in it say how.

`openh264.csv` comes from `../openh264-bench`, which builds OpenH264 from source through the `openh264` crate. Run it as:

```bash
cargo run --release -- <raw.yuv> <width> <height> <bps> <screen|camera> <threads> <out.h264>
```

## iroh-bench/

Build it with:

```bash
cargo build --release
```

- `videobench rtt` measures frame-sized messages on loopback, one bidirectional stream each, plus 1,100-byte datagrams. Results are in `rtt.txt`.
- `videobench fanout <trace> <viewers>` starts a host process that forwards each frame, on its own unidirectional stream, to every viewer. It reports the host's CPU from `/proc` and the sender-to-viewer latency. Results are in `fanout.txt`.

The traces are per-frame sizes from x264 veryfast zerolatency CBR encodes of the trailer: 2.5 Mbps at 720p, 4.5 Mbps at 1080p, with a keyframe every 60 frames plus scene cuts.

## webkit-probe/

`probe.py` runs under the system Python 3.12 with `gir1.2-webkit2-4.1` and `python3-gi-cairo`. Start it as:

```bash
xvfb-run -a python3.12 probe.py <tauri|https|http> <outdir>
```

It reports on:

- WebCodecs support and real H.264 and VP8 decodes.
- A muted YouTube IFrame player.

It needs two samples beside it:

```bash
ffmpeg -f lavfi -i testsrc2=size=640x360:rate=30 -frames:v 30 -c:v libx264 -profile:v baseline -g 30 -bf 0 -x264-params aud=1 -bsf:v h264_mp4toannexb -f h264 sample.h264
```

```bash
ffmpeg -f lavfi -i testsrc2=size=640x360:rate=30 -frames:v 30 -c:v libvpx -deadline realtime -b:v 500k -f ivf sample.ivf
```

Set `BASE=https://...` to try another https base. `results/` holds:

- the JSON lines from each run;
- `nolibav.jsonl`, a run with GStreamer's libav plugin hidden;
- `appid.jsonl`, a run with the base `https://dev.audiomosh.desktop`;
- screenshots of error 153 at `tauri://` and of the https run.

YouTube refused this VM's address, so the https runs stop at error 150.
