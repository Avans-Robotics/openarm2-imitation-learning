//! camcheck: capture one V4L2 camera (YUYV) natively for N seconds and report
//! frame health. Run one process per camera to test several in parallel.
//!
//!   camcheck <name> <device> <width> <height> <fps> <seconds> [snapshot_dir]
//!
//! Per frame it checks, without decoding to RGB:
//! - driver level: sequence gaps (dropped frames), V4L2 ERROR flag (uvcvideo
//!   marks frames whose USB transfer had errors), short frames (bytesused <
//!   width*height*2);
//! - image level: "zero rows" (a full row of zero bytes: lost USB data, shows
//!   as a green line after YUYV->RGB), and "tears": a horizontal band that
//!   differs from both neighbouring frames while those two agree (catches
//!   shifted/garbled bands, ignores normal motion). Luma is box-averaged to
//!   960 px wide (4x4 blocks) like the earlier OpenCV test.

use std::{env, fs, io::Write, time::Instant};
use v4l::buffer::{Flags, Type};
use v4l::io::mmap::Stream;
use v4l::io::traits::CaptureStream;
use v4l::video::capture::Parameters;
use v4l::video::Capture;
use v4l::{Device, FourCC};

const BLOCK: usize = 4; // 4x4 luma box average
const BAND_ROWS: usize = 10; // rows (of the small image) per band

fn small_luma(buf: &[u8], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (sw, sh) = (w / BLOCK, h / BLOCK);
    let mut out = vec![0f32; sw * sh];
    for sy in 0..sh {
        for sx in 0..sw {
            let mut acc = 0u32;
            for dy in 0..BLOCK {
                let row = (sy * BLOCK + dy) * w * 2;
                for dx in 0..BLOCK {
                    acc += buf[row + (sx * BLOCK + dx) * 2] as u32; // Y of YUYV
                }
            }
            out[sy * sw + sx] = acc as f32 / (BLOCK * BLOCK) as f32;
        }
    }
    (out, sw, sh)
}

fn band_diffs(a: &[f32], b: &[f32], sw: usize, sh: usize) -> Vec<f32> {
    (0..sh / BAND_ROWS)
        .map(|band| {
            let s = band * BAND_ROWS * sw;
            let e = s + BAND_ROWS * sw;
            a[s..e].iter().zip(&b[s..e]).map(|(x, y)| (x - y).abs()).sum::<f32>() / (e - s) as f32
        })
        .collect()
}

fn zero_rows(buf: &[u8], w: usize, h: usize) -> usize {
    (0..h).filter(|&y| buf[y * w * 2..(y + 1) * w * 2].iter().all(|&b| b == 0)).count()
}

fn write_pgm(path: &str, img: &[f32], sw: usize, sh: usize) {
    if let Ok(mut f) = fs::File::create(path) {
        let _ = write!(f, "P5\n{sw} {sh}\n255\n");
        let _ = f.write_all(&img.iter().map(|v| v.clamp(0.0, 255.0) as u8).collect::<Vec<_>>());
    }
}

fn main() -> std::io::Result<()> {
    let a: Vec<String> = env::args().collect();
    if a.len() < 7 {
        eprintln!("usage: camcheck <name> <device> <width> <height> <fps> <seconds> [snapshot_dir]");
        std::process::exit(2);
    }
    let (name, path) = (&a[1], &a[2]);
    let (w, h, fps, secs): (usize, usize, u32, f64) =
        (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap(), a[6].parse().unwrap());
    let snap_dir = a.get(7).cloned();

    let dev = Device::with_path(path)?;
    let mut fmt = dev.format()?;
    fmt.width = w as u32;
    fmt.height = h as u32;
    fmt.fourcc = FourCC::new(b"YUYV");
    let fmt = dev.set_format(&fmt)?;
    let params = dev.set_params(&Parameters::with_fps(fps))?;
    if fmt.width as usize != w || fmt.height as usize != h || fmt.fourcc != FourCC::new(b"YUYV") {
        eprintln!("{name}: driver gave {}x{} {}", fmt.width, fmt.height, fmt.fourcc);
        std::process::exit(1);
    }
    let expected = w * h * 2;
    let mut stream = Stream::with_buffers(&dev, Type::VideoCapture, 4)?;

    // Warm-up: the first frames after stream-on are often incomplete.
    for _ in 0..10 {
        stream.next()?;
    }

    let (mut frames, mut gaps, mut dropped, mut errflag, mut short, mut zrow) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut tears = 0u64;
    let mut last_seq: Option<u32> = None;
    // window of (small luma, frame index) for the neighbour test
    let mut win: Vec<(Vec<f32>, u64)> = Vec::with_capacity(3);
    let mut saved = 0;
    let t0 = Instant::now();
    while t0.elapsed().as_secs_f64() < secs {
        let (buf, meta) = stream.next()?;
        let used = meta.bytesused as usize;
        frames += 1;
        if let Some(prev) = last_seq {
            let step = meta.sequence.wrapping_sub(prev);
            if step > 1 {
                gaps += 1;
                dropped += (step - 1) as u64;
            }
        }
        last_seq = Some(meta.sequence);
        if meta.flags.contains(Flags::ERROR) {
            errflag += 1;
        }
        if used < expected {
            short += 1;
            continue; // can't analyse an incomplete frame
        }
        let zr = zero_rows(buf, w, h);
        if zr > 0 {
            zrow += 1;
        }
        let (small, sw, sh) = small_luma(buf, w, h);
        if win.len() == 3 {
            win.remove(0);
        }
        win.push((small, frames));
        if win.len() == 3 {
            let (pa, pb, pc) = (&win[0].0, &win[1].0, &win[2].0);
            let dp = band_diffs(pb, pa, sw, sh);
            let dn = band_diffs(pb, pc, sw, sh);
            let dnb = band_diffs(pa, pc, sw, sh);
            if (0..dp.len()).any(|i| dp[i] > 12.0 && dn[i] > 12.0 && dnb[i] < 6.0) {
                tears += 1;
                if let (Some(dir), true) = (&snap_dir, saved < 3) {
                    write_pgm(&format!("{dir}/rust_{name}_tear{saved}.pgm"), pb, sw, sh);
                    saved += 1;
                }
            }
        }
    }
    let el = t0.elapsed().as_secs_f64();
    let pct = |n: u64| 100.0 * n as f64 / frames.max(1) as f64;
    println!(
        "{name:12} {w}x{h} @{}fps(set {}): {frames} frames {:.1} fps | dropped {dropped} in {gaps} gaps | \
         error-flag {errflag} ({:.2}%) | short {short} ({:.2}%) | zero-row {zrow} ({:.2}%) | tears {tears} ({:.2}%)",
        fps, params.interval.denominator / params.interval.numerator.max(1),
        frames as f64 / el, pct(errflag), pct(short), pct(zrow), pct(tears)
    );
    Ok(())
}
