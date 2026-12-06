//! Throwaway iroh bench for the video spike. Not part of the repo.
//!
//! `videobench rtt`                      one process: frame-sized messages on a stream per frame, and datagrams
//! `videobench fanout <trace> <viewers>` a host child process forwards a sender's frames to N viewers
//! `videobench host`                     (child) prints its address, forwards every uni stream to every viewer

use std::net::Ipv4Addr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use iroh::endpoint::{Connection, QuicTransportConfig, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Mutex;

const ALPN: &[u8] = b"videobench/0";
const MAX_FRAME: usize = 4 * 1024 * 1024;

fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(256u32.into())
        .max_concurrent_bidi_streams(16u32.into())
        .stream_receive_window((2u32 * 1024 * 1024).into())
        .receive_window((16u32 * 1024 * 1024).into())
        .send_window(32 * 1024 * 1024)
        .datagram_receive_buffer_size(Some(1024 * 1024))
        .build()
}

async fn bind() -> Result<Endpoint> {
    Ok(Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))?
        .secret_key(SecretKey::generate())
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport())
        .bind()
        .await?)
}

fn now_ns() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() {
        return f64::NAN;
    }
    let i = ((v.len() as f64 - 1.0) * p).round() as usize;
    v[i]
}

fn summary(name: &str, mut v: Vec<f64>) {
    let n = v.len();
    let mean = v.iter().sum::<f64>() / n as f64;
    println!(
        "{name}: n={n} mean={mean:.2}ms p50={:.2}ms p90={:.2}ms p99={:.2}ms max={:.2}ms",
        pct(&mut v, 0.5),
        pct(&mut v, 0.9),
        pct(&mut v, 0.99),
        pct(&mut v, 1.0)
    );
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("rtt") => rtt().await,
        Some("host") => host().await,
        Some("fanout") => fanout(&args[2], args[3].parse()?).await,
        _ => anyhow::bail!("usage: videobench rtt | fanout <trace> <viewers> | host"),
    }
}

/// Stream per frame: the client writes N bytes on a new bidi stream and finishes it; the server
/// reads it to the end and answers one byte. Sequential, so this is latency, not throughput.
async fn rtt() -> Result<()> {
    let server = bind().await?;
    let client = bind().await?;
    let addr = server.addr();
    let srv = server.clone();
    tokio::spawn(async move {
        while let Some(inc) = srv.accept().await {
            let conn = inc.accept().unwrap().await.unwrap();
            let c2 = conn.clone();
            tokio::spawn(async move {
                while let Ok(dg) = c2.read_datagram().await {
                    let _ = c2.send_datagram(dg);
                }
            });
            tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                    tokio::spawn(async move {
                        let _ = recv.read_to_end(MAX_FRAME).await.unwrap();
                        send.write_all(&[1]).await.unwrap();
                        send.finish().unwrap();
                    });
                }
            });
        }
    });
    let conn = client.connect(addr, ALPN).await?;
    println!("max_datagram_size on loopback: {:?}", conn.max_datagram_size());
    // warm up
    for _ in 0..50 {
        one_frame(&conn, 10_000).await?;
    }
    for size in [1_100usize, 10_000, 40_000, 150_000, 500_000] {
        let mut v = Vec::new();
        for _ in 0..400 {
            v.push(one_frame(&conn, size).await?);
        }
        summary(&format!("stream rtt {size} B"), v);
    }
    let mut v = Vec::new();
    let payload = vec![7u8; 1_100];
    for _ in 0..1000 {
        let t = Instant::now();
        conn.send_datagram(payload.clone().into())?;
        let _ = conn.read_datagram().await?;
        v.push(t.elapsed().as_secs_f64() * 1e3);
    }
    summary("datagram rtt 1100 B", v);
    Ok(())
}

async fn one_frame(conn: &Connection, size: usize) -> Result<f64> {
    let buf = vec![0u8; size];
    let t = Instant::now();
    let (mut send, mut recv) = conn.open_bi().await?;
    send.write_all(&buf).await?;
    send.finish()?;
    let _ = recv.read_to_end(16).await?;
    Ok(t.elapsed().as_secs_f64() * 1e3)
}

/// The host: the first connection to send `S` on a bidi stream is the sender; every other
/// connection is a viewer. Each frame from the sender is read whole, then written to each viewer
/// on a new uni stream (store and forward, no decoding).
async fn host() -> Result<()> {
    let ep = bind().await?;
    println!("ADDR {} {}", ep.id(), ep.bound_sockets()[0]);
    let viewers: Arc<Mutex<Vec<Connection>>> = Arc::default();
    while let Some(inc) = ep.accept().await {
        let conn = inc.accept()?.await?;
        let viewers = viewers.clone();
        tokio::spawn(async move {
            let Ok((mut s, mut r)) = conn.accept_bi().await else { return };
            let role = r.read_to_end(1).await.unwrap_or_default();
            let _ = s.write_all(b"k").await;
            let _ = s.finish();
            if role == b"V" {
                viewers.lock().await.push(conn);
                return;
            }
            while let Ok(mut recv) = conn.accept_uni().await {
                let viewers = viewers.clone();
                tokio::spawn(async move {
                    let Ok(frame) = recv.read_to_end(MAX_FRAME).await else { return };
                    let frame = bytes_of(frame);
                    for v in viewers.lock().await.iter() {
                        let v = v.clone();
                        let frame = frame.clone();
                        tokio::spawn(async move {
                            if let Ok(mut s) = v.open_uni().await {
                                let _ = s.write_chunk(frame).await;
                                let _ = s.finish();
                            }
                        });
                    }
                });
            }
        });
    }
    Ok(())
}

fn bytes_of(v: Vec<u8>) -> bytes::Bytes {
    v.into()
}

fn cpu_ticks(pid: u32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let after = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = after.split_whitespace().collect();
    // fields after the comm: state is index 0, utime is field 14 overall -> index 11 here
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

async fn fanout(trace: &str, viewers: usize) -> Result<()> {
    let sizes: Vec<usize> = std::fs::read_to_string(trace)?
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    let exe = std::env::current_exe()?;
    let mut child = tokio::process::Command::new(exe)
        .arg("host")
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = lines.next_line().await?.context("host said nothing")?;
    let mut parts = line.split_whitespace().skip(1);
    let id = EndpointId::from_str(parts.next().unwrap())?;
    let sock = parts.next().unwrap().parse()?;
    let addr = EndpointAddr::from_parts(id, [TransportAddr::Ip(sock)]);

    // viewers
    let lat: Arc<std::sync::Mutex<Vec<(usize, f64)>>> = Arc::default();
    let mut vconns = Vec::new();
    for _ in 0..viewers {
        let ep = bind().await?;
        let conn = ep.connect(addr.clone(), ALPN).await?;
        let (mut s, mut r) = conn.open_bi().await?;
        s.write_all(b"V").await?;
        s.finish()?;
        r.read_to_end(1).await?;
        let lat = lat.clone();
        let c = conn.clone();
        tokio::spawn(async move {
            while let Ok(mut recv) = c.accept_uni().await {
                let lat = lat.clone();
                tokio::spawn(async move {
                    let Ok(f) = recv.read_to_end(MAX_FRAME).await else { return };
                    let sent = u64::from_le_bytes(f[4..12].try_into().unwrap());
                    let ms = (now_ns().saturating_sub(sent)) as f64 / 1e6;
                    lat.lock().unwrap().push((f.len(), ms));
                });
            }
        });
        vconns.push((ep, conn));
    }
    // sender
    let sep = bind().await?;
    let sconn = sep.connect(addr.clone(), ALPN).await?;
    let (mut s, mut r) = sconn.open_bi().await?;
    s.write_all(b"S").await?;
    s.finish()?;
    r.read_to_end(1).await?;

    tokio::time::sleep(Duration::from_millis(300)).await;
    let t0 = Instant::now();
    let c0 = cpu_ticks(pid);
    let mut tick = tokio::time::interval(Duration::from_micros(33_333));
    let total_bytes: usize = sizes.iter().sum();
    for (seq, &size) in sizes.iter().enumerate() {
        tick.tick().await;
        let mut buf = vec![0u8; size.max(16)];
        buf[0..4].copy_from_slice(&(seq as u32).to_le_bytes());
        buf[4..12].copy_from_slice(&now_ns().to_le_bytes());
        let c = sconn.clone();
        tokio::spawn(async move {
            let mut st = c.open_uni().await.unwrap();
            st.write_all(&buf).await.unwrap();
            st.finish().unwrap();
        });
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let wall = t0.elapsed().as_secs_f64();
    let c1 = cpu_ticks(pid);
    let host_cpu = (c1 - c0) as f64 / 100.0 / wall * 100.0;
    let v = lat.lock().unwrap().clone();
    let expect = sizes.len() * viewers;
    let secs = sizes.len() as f64 / 30.0;
    println!(
        "fanout trace={trace} viewers={viewers} frames={} in_kbps={:.0} host_out_mbps={:.1} delivered={}/{} host_cpu={:.1}% of one core over {:.1}s",
        sizes.len(),
        total_bytes as f64 * 8.0 / secs / 1e3,
        total_bytes as f64 * 8.0 * viewers as f64 / secs / 1e6,
        v.len(),
        expect,
        host_cpu,
        wall
    );
    let big = sizes.iter().copied().max().unwrap_or(0) / 3;
    summary("  all frames sender->viewer", v.iter().map(|x| x.1).collect());
    summary(
        &format!("  frames > {big} B (keyframes)"),
        v.iter().filter(|x| x.0 > big).map(|x| x.1).collect(),
    );
    child.kill().await.ok();
    Ok(())
}
