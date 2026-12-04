//! dora-v4l2-capture: drop-in replacement for `opencv-video-capture` for
//! YUYV (uncompressed) USB cameras, e.g. the ZED Mini and the Arducam B0495.
//!
//! Unlike OpenCV, it looks at what the kernel driver reports for every frame
//! and DROPS frames that uvcvideo flags with V4L2_BUF_FLAG_ERROR or that are
//! shorter than a full frame (lost USB data). OpenCV passes those on, which
//! shows up as green lines or shifted bands in the images.
//!
//! Input  `tick`   one image per tick (e.g. 30 Hz camera tick)
//! Output `image`  bgr8, metadata encoding/width/height/primitive like
//!                 opencv-video-capture
//!
//! Environment: CAPTURE_PATH (device), IMAGE_WIDTH, IMAGE_HEIGHT,
//! CAPTURE_FPS (default 30), STATS_INTERVAL_S (default 10, 0 = off),
//! CONVERT_THREADS (default 2), ENCODING (bgr8 | jpeg, default bgr8),
//! JPEG_QUALITY (default 90).
//!
//! Use ENCODING=jpeg for cameras that go straight to the recorder (it saves
//! each image as received, with the encoding as file extension).
//!
//! CONVERT_THREADS: the YUYV->BGR conversion runs on this many threads. Using
//! all cores in a burst every frame made the ZED's USB errors ~3x more frequent
//! on the laptop (10% vs 3% flagged frames in the dora pipeline); 1 or 2
//! threads keep up with 3840x1080 at 30 fps.

use std::env;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dora_node_api::dora_core::config::DataId;
use dora_node_api::{DoraNode, Event, MetadataParameters, Parameter};
use rayon::prelude::*;
use v4l::buffer::{Flags, Type};
use v4l::io::mmap::Stream;
use v4l::io::traits::CaptureStream;
use v4l::video::capture::Parameters;
use v4l::video::Capture;
use v4l::{Device, FourCC};

const STALL_TIMEOUT: Duration = Duration::from_secs(1);
const GIVE_UP: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Stats {
    frames: u64,
    flagged: u64,
    short: u64,
    dropped_seq: u64,
    restarts: u64,
}

struct Latest {
    yuyv: Vec<u8>,
    id: u64, // increments for every good frame
    alive: bool,
}

fn env_num<T: std::str::FromStr>(key: &str, default: Option<T>) -> T {
    match env::var(key).ok().and_then(|v| v.parse().ok()).or(default) {
        Some(v) => v,
        None => panic!("{key} must be set"),
    }
}

/// YUYV (BT.601 limited range, as libv4l/OpenCV) -> BGR, rows in parallel.
fn yuyv_to_bgr(src: &[u8], dst: &mut [u8], w: usize) {
    dst.par_chunks_mut(w * 3).zip(src.par_chunks(w * 2)).for_each(|(out, inp)| {
        for (o, i) in out.chunks_exact_mut(6).zip(inp.chunks_exact(4)) {
            let (u, v) = (i[1] as i32 - 128, i[3] as i32 - 128);
            for (k, y) in [i[0], i[2]].into_iter().enumerate() {
                let c = 298 * (y as i32 - 16);
                let px = &mut o[k * 3..k * 3 + 3];
                px[0] = ((c + 516 * u + 128) >> 8).clamp(0, 255) as u8; // B
                px[1] = ((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8; // G
                px[2] = ((c + 409 * v + 128) >> 8).clamp(0, 255) as u8; // R
            }
        }
    });
}

/// One streaming session; returns on error, including a stall (no frame for
/// STALL_TIMEOUT).
fn stream_session(path: &str, w: usize, h: usize, fps: u32, shared: &Arc<(Mutex<Latest>, Condvar)>, stats: &Arc<Mutex<Stats>>) -> std::io::Result<()> {
    let dev = Device::with_path(path)?;
    let mut fmt = dev.format()?;
    fmt.width = w as u32;
    fmt.height = h as u32;
    fmt.fourcc = FourCC::new(b"YUYV");
    let fmt = dev.set_format(&fmt)?;
    if fmt.width as usize != w || fmt.height as usize != h || fmt.fourcc != FourCC::new(b"YUYV") {
        return Err(std::io::Error::other(format!(
            "driver offers {}x{} {} instead of {w}x{h} YUYV", fmt.width, fmt.height, fmt.fourcc
        )));
    }
    dev.set_params(&Parameters::with_fps(fps))?;
    let expected = w * h * 2;
    let mut stream = Stream::with_buffers(&dev, Type::VideoCapture, 4)?;
    stream.set_timeout(STALL_TIMEOUT);
    let mut last_seq: Option<u32> = None;
    println!("[v4l2-capture] {path}: {w}x{h} YUYV @ {fps} fps");
    loop {
        let (buf, meta) = stream.next()?;
        let bad_flag = meta.flags.contains(Flags::ERROR);
        let short = (meta.bytesused as usize) < expected;
        {
            let mut s = stats.lock().unwrap();
            s.frames += 1;
            if let Some(prev) = last_seq {
                s.dropped_seq += meta.sequence.wrapping_sub(prev).saturating_sub(1) as u64;
            }
            s.flagged += bad_flag as u64;
            s.short += (short && !bad_flag) as u64;
        }
        last_seq = Some(meta.sequence);
        if bad_flag || short {
            continue; // never hand on a faulty frame
        }
        let (lock, cv) = &**shared;
        let mut latest = lock.lock().unwrap();
        latest.yuyv.clear();
        latest.yuyv.extend_from_slice(&buf[..expected]);
        latest.id += 1;
        cv.notify_all();
    }
}

/// Recovery for a camera that streams no frames: briefly stream a DIFFERENT
/// YUYV mode, then the caller reopens the configured one. The Arducam B0495
/// firmware has been seen to hang in its 960x600 mode (no frames, no kernel
/// error, reopening doesn't help); switching to another mode and back fixes
/// it (OpenCV did this by accident when probing formats).
fn mode_flip(path: &str, w: usize, h: usize) -> std::io::Result<(u32, u32)> {
    let dev = Device::with_path(path)?;
    let yuyv = FourCC::new(b"YUYV");
    let other = dev
        .enum_framesizes(yuyv)?
        .into_iter()
        .flat_map(|s| s.size.to_discrete())
        .map(|d| (d.width, d.height))
        .find(|&(fw, fh)| (fw as usize, fh as usize) != (w, h))
        .ok_or_else(|| std::io::Error::other("no other YUYV mode to switch to"))?;
    let mut fmt = dev.format()?;
    fmt.width = other.0;
    fmt.height = other.1;
    fmt.fourcc = yuyv;
    dev.set_format(&fmt)?;
    let mut stream = Stream::with_buffers(&dev, Type::VideoCapture, 2)?;
    stream.set_timeout(Duration::from_secs(2));
    for _ in 0..3 {
        stream.next()?;
    }
    Ok(other)
}

/// Keep the camera streaming: a stalled or failed stream is closed and
/// reopened (the Arducams have been seen to stop delivering frames without
/// any kernel error). Gives up after GIVE_UP without a working stream.
fn capture_loop(path: String, w: usize, h: usize, fps: u32, shared: Arc<(Mutex<Latest>, Condvar)>, stats: Arc<Mutex<Stats>>) {
    let mut failing_since: Option<Instant> = None;
    loop {
        let before = stats.lock().unwrap().frames;
        let err = stream_session(&path, w, h, fps, &shared, &stats).unwrap_err();
        let got_frames = stats.lock().unwrap().frames > before;
        if got_frames {
            failing_since = None;
        }
        let since = *failing_since.get_or_insert_with(Instant::now);
        if since.elapsed() > GIVE_UP {
            eprintln!("[v4l2-capture] {path}: no working stream for {GIVE_UP:?} ({err}); giving up");
            break;
        }
        let what = if err.kind() == std::io::ErrorKind::TimedOut { "stalled (no frame)".to_string() } else { err.to_string() };
        stats.lock().unwrap().restarts += 1;
        // A stall gets the mode switch first; plain reopening alone does not
        // revive a hung Arducam.
        let flip = if got_frames && err.kind() != std::io::ErrorKind::TimedOut {
            String::new()
        } else {
            match mode_flip(&path, w, h) {
                Ok((fw, fh)) => format!(" (after a {fw}x{fh} mode switch)"),
                Err(e) => format!(" (mode switch failed: {e})"),
            }
        };
        println!("[v4l2-capture] {path}: {what}; restarting stream{flip}");
        thread::sleep(Duration::from_millis(200));
    }
    let (lock, cv) = &*shared;
    lock.lock().unwrap().alive = false;
    cv.notify_all();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path: String = env_num("CAPTURE_PATH", None);
    let w: usize = env_num("IMAGE_WIDTH", None);
    let h: usize = env_num("IMAGE_HEIGHT", None);
    let fps: u32 = env_num("CAPTURE_FPS", Some(30));
    let stats_every: f64 = env_num("STATS_INTERVAL_S", Some(10.0));
    let threads: usize = env_num("CONVERT_THREADS", Some(2));
    let encoding: String = env_num("ENCODING", Some("bgr8".to_string()));
    let quality: u8 = env_num("JPEG_QUALITY", Some(90));
    if encoding != "bgr8" && encoding != "jpeg" {
        return Err(format!("ENCODING must be bgr8 or jpeg, got {encoding}").into());
    }
    let mut bgr = if encoding == "jpeg" { vec![0u8; w * h * 3] } else { Vec::new() };
    let mut jpeg = Vec::new();
    rayon::ThreadPoolBuilder::new().num_threads(threads.max(1)).build_global()?;

    let shared = Arc::new((Mutex::new(Latest { yuyv: Vec::new(), id: 0, alive: true }), Condvar::new()));
    let stats = Arc::new(Mutex::new(Stats::default()));
    {
        let (shared, stats, path) = (shared.clone(), stats.clone(), path.clone());
        thread::spawn(move || capture_loop(path, w, h, fps, shared, stats));
    }

    let (mut node, mut events) = DoraNode::init_from_env()?;
    let output = DataId::from("image".to_owned());
    let frame_wait = Duration::from_secs_f64(1.5 / fps as f64);
    let mut yuyv = Vec::new();
    let mut last_sent = 0u64;
    let mut sent = 0u64;
    let mut skipped = 0u64;
    let mut last_stats = Instant::now();

    while let Some(event) = events.recv() {
        match event {
            Event::Input { id, .. } if id.as_str() == "tick" => {
                // Wait briefly for a frame newer than the last one sent (keeps
                // the output paced by the camera). Never resend an old frame:
                // a stalled camera must show up as a lower rate, not as a
                // frozen image in the UI and the recordings.
                let (lock, cv) = &*shared;
                let mut latest = lock.lock().unwrap();
                if latest.id == last_sent && latest.alive {
                    latest = cv.wait_timeout_while(latest, frame_wait, |l| l.id == last_sent && l.alive).unwrap().0;
                }
                if !latest.alive {
                    return Err(format!("camera {path} stopped").into());
                }
                let fresh = latest.id != last_sent;
                if fresh {
                    last_sent = latest.id;
                    std::mem::swap(&mut yuyv, &mut latest.yuyv);
                } else {
                    skipped += 1;
                }
                drop(latest);
                if stats_every > 0.0 && last_stats.elapsed().as_secs_f64() >= stats_every {
                    let s = stats.lock().unwrap();
                    let pct = |n: u64| 100.0 * n as f64 / s.frames.max(1) as f64;
                    println!(
                        "[v4l2-capture] {path}: {} frames, dropped faulty {} ({:.2}%: {} error-flag, {} short), \
                         {} lost in transfer, {sent} sent, {skipped} ticks without a new frame, {} stream restarts",
                        s.frames, s.flagged + s.short, pct(s.flagged + s.short), s.flagged, s.short, s.dropped_seq, s.restarts
                    );
                    last_stats = Instant::now();
                }
                if !fresh {
                    continue;
                }

                let mut params = MetadataParameters::default();
                params.insert("encoding".into(), Parameter::String(encoding.clone()));
                params.insert("width".into(), Parameter::Integer(w as i64));
                params.insert("height".into(), Parameter::Integer(h as i64));
                params.insert("primitive".into(), Parameter::String("image".into()));
                // Convert straight into dora's shared-memory sample (UInt8 array).
                if encoding == "jpeg" {
                    yuyv_to_bgr(&yuyv, &mut bgr, w);
                    jpeg.clear();
                    jpeg_encoder::Encoder::new(&mut jpeg, quality)
                        .encode(&bgr, w as u16, h as u16, jpeg_encoder::ColorType::Bgr)?;
                    node.send_output_raw(output.clone(), params, jpeg.len(), |out| out.copy_from_slice(&jpeg))?;
                } else {
                    node.send_output_raw(output.clone(), params, w * h * 3, |out| yuyv_to_bgr(&yuyv, out, w))?;
                }
                sent += 1;
            }
            Event::InputClosed { id } if id.as_str() == "tick" => break,
            Event::Stop(_) => break,
            _ => {}
        }
    }
    Ok(())
}
