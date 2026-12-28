//! Voice matching against an enrolled voiceprint.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig, Wave};

use crate::motion::FPS;

const RATE: usize = 16_000;
const WINDOW: usize = RATE * 3 / 2;
/// Samples between voice windows, in motion-sample steps (0.5 s).
const STEP: usize = 2;

pub fn load(path: &Path) -> Result<Vec<f32>> {
    let wave = Wave::read(path.to_str().context("audio path is not UTF-8")?)
        .with_context(|| format!("reading {}", path.display()))?;
    ensure!(wave.sample_rate() as usize == RATE, "audio must be 16 kHz");
    Ok(wave.samples().to_vec())
}

pub fn extractor(model: &Path) -> Result<SpeakerEmbeddingExtractor> {
    let config = SpeakerEmbeddingExtractorConfig {
        model: Some(model.to_string_lossy().into_owned()),
        ..Default::default()
    };
    SpeakerEmbeddingExtractor::create(&config)
        .with_context(|| format!("loading the voice model {}", model.display()))
}

fn embed(extractor: &SpeakerEmbeddingExtractor, audio: &[f32]) -> Option<Vec<f32>> {
    let stream = extractor.create_stream()?;
    stream.accept_waveform(RATE as i32, audio);
    stream.input_finished();
    let mut v = extractor.compute(&stream)?;
    normalise(&mut v);
    Some(v)
}

fn normalise(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= norm);
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Number of motion-rate samples covered by `audio`.
pub fn samples(audio: &[f32]) -> usize {
    audio.len() * FPS / RATE
}

/// One embedding per 0.5 s, centred on that moment. `None` near the ends or in silence.
pub fn embeddings(model: &Path, threads: usize, audio: &[f32]) -> Result<Vec<Option<Vec<f32>>>> {
    let count = samples(audio).div_ceil(STEP);
    let mut out = vec![None; count];
    let chunk = count.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| -> Result<()> {
        let mut jobs = Vec::new();
        for (n, slots) in out.chunks_mut(chunk).enumerate() {
            jobs.push(scope.spawn(move || -> Result<()> {
                let extractor = extractor(model)?;
                for (i, slot) in slots.iter_mut().enumerate() {
                    let centre = (n * chunk + i) * STEP * RATE / FPS;
                    let Some(from) = centre.checked_sub(WINDOW / 2) else {
                        continue;
                    };
                    let Some(window) = audio.get(from..from + WINDOW) else {
                        continue;
                    };
                    if rms_db(window) > -50.0 {
                        *slot = embed(&extractor, window);
                    }
                }
                Ok(())
            }));
        }
        for job in jobs {
            job.join().expect("voice thread panicked")?;
        }
        Ok(())
    })?;
    Ok(out)
}

/// Averages the windows in `[from, to)` seconds into a voiceprint.
pub fn enrol(embeddings: &[Option<Vec<f32>>], from: usize, to: usize) -> Result<Vec<f32>> {
    let per_second = FPS / STEP;
    let range = from * per_second..(to * per_second).min(embeddings.len());
    let used: Vec<_> = embeddings
        .get(range)
        .context("bad range")?
        .iter()
        .flatten()
        .collect();
    ensure!(
        used.len() >= 10,
        "need at least 5 s of speech to enrol a voice"
    );
    let mut print = vec![0.0; used[0].len()];
    for e in used {
        print.iter_mut().zip(e).for_each(|(p, x)| *p += x);
    }
    normalise(&mut print);
    Ok(print)
}

/// Similarity to the voiceprint for every motion sample; 0 where unknown.
pub fn similarity(embeddings: &[Option<Vec<f32>>], print: &[f32], samples: usize) -> Vec<f32> {
    (0..samples)
        .map(|i| embeddings[i / STEP].as_ref().map_or(0.0, |e| dot(e, print)))
        .collect()
}

fn rms_db(x: &[f32]) -> f32 {
    let power = x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32;
    10.0 * power.max(1e-10).log10()
}

pub fn save(path: &Path, print: &[f32]) -> Result<()> {
    let text: Vec<String> = print.iter().map(f32::to_string).collect();
    std::fs::write(path, text.join("\n")).with_context(|| format!("writing {}", path.display()))
}

pub fn read(path: &Path) -> Result<Vec<f32>> {
    let print = std::fs::read_to_string(path)
        .with_context(|| format!("reading voiceprint {}", path.display()))?
        .lines()
        .map(|l| l.parse().context("bad voiceprint"))
        .collect::<Result<Vec<f32>>>()?;
    ensure!(!print.is_empty(), "voiceprint {} is empty", path.display());
    Ok(print)
}
