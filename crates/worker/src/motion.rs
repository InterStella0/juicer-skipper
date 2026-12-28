//! Per-tile picture motion, sampled from a low-resolution greyscale decode.

use std::{
    io::{ErrorKind, Read},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};

use crate::detect::Motion;

pub const FPS: usize = 4;
const WIDTH: usize = 320;
const HEIGHT: usize = 180;
const TILE: usize = 20;
const COLS: usize = WIDTH / TILE;
const ROWS: usize = HEIGHT / TILE;
const TILES: usize = COLS * ROWS;

/// Mean absolute luma change of every tile against the previous sample.
type TileMotion = [f32; TILES];

/// Typical (median) and busiest (90th percentile) tile motion in the right half
/// of the picture, which is never facecam or chat.
fn source(sample: &TileMotion) -> Motion {
    let mut v: Vec<f32> = (0..TILES)
        .filter(|t| t % COLS >= COLS / 2)
        .map(|t| sample[t])
        .collect();
    v.sort_by(f32::total_cmp);
    Motion {
        typical: v[v.len() / 2],
        busiest: v[v.len() * 9 / 10],
    }
}

/// Decodes `video` and returns the motion of the source per sample; the first is zero.
pub fn measure(video: &Path) -> Result<Vec<Motion>> {
    let filter = format!("fps={FPS},scale={WIDTH}:{HEIGHT}:flags=area,format=gray");
    let mut child = Command::new("ffmpeg")
        .args(["-v", "fatal", "-i"])
        .arg(video)
        .args(["-an", "-vf", &filter, "-f", "rawvideo", "-"])
        .stdout(Stdio::piped())
        .spawn()
        .context("starting ffmpeg")?;
    let mut out = child.stdout.take().context("ffmpeg stdout")?;

    let mut previous: Option<Vec<u8>> = None;
    let mut frame = vec![0u8; WIDTH * HEIGHT];
    let mut samples = Vec::new();
    loop {
        match out.read_exact(&mut frame) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e).context("reading frames"),
        }
        samples.push(source(&match &previous {
            Some(p) => tile_motion(p, &frame),
            None => [0.0; TILES],
        }));
        previous = Some(frame.clone());
    }
    ensure!(
        child.wait()?.success(),
        "ffmpeg failed on {}",
        video.display()
    );
    ensure!(!samples.is_empty(), "no frames in {}", video.display());
    Ok(samples)
}

fn tile_motion(a: &[u8], b: &[u8]) -> TileMotion {
    let mut sums = [0u32; TILES];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let i = y * WIDTH + x;
            sums[(y / TILE) * COLS + x / TILE] += u32::from(a[i].abs_diff(b[i]));
        }
    }
    sums.map(|s| s as f32 / (TILE * TILE) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_changed_tile_moves() {
        let a = vec![10u8; WIDTH * HEIGHT];
        let mut b = a.clone();
        for y in 0..TILE {
            for x in 0..TILE {
                b[(y + TILE) * WIDTH + x + 2 * TILE] = 14;
            }
        }
        let m = tile_motion(&a, &b);
        assert_eq!(m[COLS + 2], 4.0);
        assert_eq!(m.iter().filter(|v| **v > 0.0).count(), 1);
    }
}
