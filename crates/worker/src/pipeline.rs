//! Turns a video id into a report. Cheapest checks run first.

use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use skipper_core::{Outcome, Report, is_reaction};

use crate::{captions, detect, fetch, motion, voice};

/// Longer videos are refused so one job cannot hold the worker for hours.
const MAX_DURATION_MS: i32 = 4 * 60 * 60 * 1000;

pub struct Settings {
    pub model: PathBuf,
    pub voiceprint: PathBuf,
    pub scratch: PathBuf,
    pub threads: usize,
}

impl Settings {
    pub fn from_env() -> Self {
        let path = |name: &str, default: &str| {
            std::env::var_os(name).map_or_else(|| default.into(), PathBuf::from)
        };
        Self {
            model: path("VOICE_MODEL", "data/models/nemo_en_titanet_small.onnx"),
            voiceprint: path("VOICEPRINT", "data/voiceprint.txt"),
            scratch: path("SCRATCH_DIR", "/tmp"),
            threads: std::env::var("VOICE_THREADS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
        }
    }
}

/// Fails if the voice model or voiceprint is unusable, before any job is taken.
pub fn check(settings: &Settings) -> Result<()> {
    let size = voice::extractor(&settings.model)?.dim() as usize;
    let print = voice::read(&settings.voiceprint)?;
    ensure!(
        print.len() == size,
        "the voiceprint was made with another voice model"
    );
    Ok(())
}

/// `channels` limits which channels are analysed; empty allows any.
pub fn analyse(settings: &Settings, id: &str, channels: &[String]) -> Report {
    let mut report = Report {
        detector_version: detect::VERSION,
        video: None,
        outcome: Outcome::NotEligible,
    };
    report.outcome = run(settings, id, channels, &mut report).unwrap_or_else(|e| {
        if e.is::<fetch::Blocked>() {
            eprintln!("{id}: {e:#}");
            return Outcome::Blocked;
        }
        Outcome::Failed {
            error: format!("{e:#}"),
        }
    });
    report
}

fn run(settings: &Settings, id: &str, channels: &[String], report: &mut Report) -> Result<Outcome> {
    // Deleted when dropped, including on failure.
    let dir = tempfile::Builder::new()
        .prefix("video-")
        .tempdir_in(&settings.scratch)
        .context("creating a scratch directory")?;
    let info = fetch::info(id, dir.path())?;
    let video = report.video.insert(info.video);
    let allowed = channels.is_empty() || channels.contains(&video.channel_id);
    if !allowed || info.live || !(1..=MAX_DURATION_MS).contains(&video.duration_ms) {
        return Ok(Outcome::NotEligible);
    }
    if !is_reaction(&video.title) {
        return Ok(Outcome::NotReaction);
    }

    let media = fetch::media(dir.path())?;
    let motion = motion::measure(&media.video)?;
    let audio = voice::load(&media.audio)?;
    let embeddings = voice::embeddings(&settings.model, settings.threads, &audio)?;
    let print = voice::read(&settings.voiceprint)?;
    let same = voice::similarity(&embeddings, &print, voice::samples(&audio));
    let words = match &media.captions {
        Some(file) => captions::parse(&std::fs::read_to_string(file)?)?,
        None => Vec::new(),
    };
    Ok(Outcome::Done {
        segments: detect::segments(&motion, &same, &words),
    })
}

/// Saves a voiceprint from seconds `from..to`, where only the target speaker talks.
pub fn enrol(settings: &Settings, id: &str, from: usize, to: usize) -> Result<()> {
    let dir = tempfile::tempdir_in(&settings.scratch)?;
    fetch::info(id, dir.path())?;
    let media = fetch::media(dir.path())?;
    let audio = voice::load(&media.audio)?;
    let embeddings = voice::embeddings(&settings.model, settings.threads, &audio)?;
    voice::save(&settings.voiceprint, &voice::enrol(&embeddings, from, to)?)
}
