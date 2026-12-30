//! Turns a video id into a report. Cheapest checks run first.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use skipper_core::{Outcome, Report, is_reaction};
use tempfile::TempDir;

use crate::{
    detect,
    fetch::{self, Channel, Media, Source},
    motion, voice,
};

/// Longer videos are refused so one job cannot hold the worker for hours.
const MAX_DURATION_MS: i32 = 4 * 60 * 60 * 1000;

pub struct Settings {
    pub model: PathBuf,
    pub voiceprint: PathBuf,
    pub scratch: PathBuf,
    pub threads: usize,
    /// Tried in order until one has the video.
    pub sources: Vec<Source>,
    /// When a source that refused this computer may be asked again.
    pub resting: RefCell<HashMap<Source, Instant>>,
}

impl Settings {
    pub fn from_env() -> Result<Self> {
        let path = |name: &str, default: &str| {
            std::env::var_os(name).map_or_else(|| default.into(), PathBuf::from)
        };
        Ok(Self {
            model: path("VOICE_MODEL", "data/models/nemo_en_titanet_small.onnx"),
            voiceprint: path("VOICEPRINT", "data/voiceprint.txt"),
            scratch: path("SCRATCH_DIR", "/tmp"),
            threads: std::env::var("VOICE_THREADS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
            sources: Source::list(
                &std::env::var("MEDIA_SOURCES").unwrap_or_else(|_| Source::DEFAULT.into()),
            )?,
            resting: RefCell::default(),
        })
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
pub fn analyse(settings: &Settings, id: &str, channels: &[Channel]) -> Report {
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

fn run(
    settings: &Settings,
    id: &str,
    channels: &[Channel],
    report: &mut Report,
) -> Result<Outcome> {
    // The media is deleted when `_dir` is dropped, including on failure.
    let (_dir, media) = match first(settings, |source, dir| {
        let info = source.info(id, dir.path(), channels)?;
        let video = report.video.insert(info.video);
        let allowed = channels.is_empty() || channels.iter().any(|c| c.id == video.channel_id);
        if !allowed || info.live || !(1..=MAX_DURATION_MS).contains(&video.duration_ms) {
            return Ok(Err(Outcome::NotEligible));
        }
        if !is_reaction(&video.title) {
            return Ok(Err(Outcome::NotReaction));
        }
        let media = source.media(dir.path())?;
        Ok(Ok((dir, media)))
    })? {
        Ok(found) => found,
        Err(outcome) => return Ok(outcome),
    };
    let motion = motion::measure(&media.video)?;
    let audio = voice::load(&media.audio)?;
    let embeddings = voice::embeddings(&settings.model, settings.threads, &audio)?;
    let print = voice::read(&settings.voiceprint)?;
    let same = voice::similarity(&embeddings, &print, voice::samples(&audio));
    Ok(Outcome::Done {
        segments: detect::segments(&motion, &same, &media.words),
    })
}

/// What `get` returns for the first source that does not fail. Each gets an empty
/// directory, so that nothing of a failed download is left for the next.
fn first<T>(settings: &Settings, mut get: impl FnMut(Source, TempDir) -> Result<T>) -> Result<T> {
    let mut failure = None;
    for &source in &settings.sources {
        let until = settings.resting.borrow().get(&source).copied();
        if until.is_some_and(|until| Instant::now() < until) {
            continue;
        }
        let dir = tempfile::Builder::new()
            .prefix("video-")
            .tempdir_in(&settings.scratch)
            .context("creating a scratch directory")?;
        let error = match get(source, dir) {
            Ok(got) => return Ok(got),
            Err(error) => error,
        };
        eprintln!("{}: {error:#}", source.name());
        if error.is::<fetch::Blocked>() {
            let until = Instant::now() + rest(source);
            settings.resting.borrow_mut().insert(source, until);
            // Any other failure says more about the video.
            failure.get_or_insert(error);
        } else {
            failure = Some(error);
        }
    }
    Err(failure.unwrap_or_else(|| fetch::Blocked("every source").into()))
}

fn rest(source: Source) -> Duration {
    Duration::from_secs(match source {
        Source::Youtube => 24 * 3600,
        Source::Site(_) => 3600,
    })
}

/// Saves a voiceprint from seconds `from..to`, where only the target speaker talks.
pub fn enrol(settings: &Settings, id: &str, from: usize, to: usize) -> Result<()> {
    let (_dir, media) = first(settings, |source, dir| {
        source.info(id, dir.path(), &[])?;
        let media: Media = source.media(dir.path())?;
        Ok((dir, media))
    })?;
    let audio = voice::load(&media.audio)?;
    let embeddings = voice::embeddings(&settings.model, settings.threads, &audio)?;
    voice::save(&settings.voiceprint, &voice::enrol(&embeddings, from, to)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::Site;

    const SITE: Source = Source::Site(Site::Savefrom);

    fn settings() -> Settings {
        Settings {
            model: PathBuf::new(),
            voiceprint: PathBuf::new(),
            scratch: std::env::temp_dir(),
            threads: 1,
            sources: vec![Source::Youtube, SITE],
            resting: RefCell::default(),
        }
    }

    fn blocked() -> anyhow::Error {
        fetch::Blocked("a test").into()
    }

    #[test]
    fn leaves_a_source_that_refused_alone() {
        let settings = settings();
        let mut asked = Vec::new();
        for _ in 0..2 {
            let got = first(&settings, |source, _| {
                asked.push(source);
                if source == SITE {
                    Ok(())
                } else {
                    Err(blocked())
                }
            });
            assert!(got.is_ok());
        }
        assert_eq!(asked, [Source::Youtube, SITE, SITE]);
    }

    #[test]
    fn is_blocked_only_if_every_source_refuses() {
        let error = first(&settings(), |source, _| -> Result<()> {
            Err(if source == SITE {
                anyhow::anyhow!("no such video")
            } else {
                blocked()
            })
        })
        .unwrap_err();
        assert!(!error.is::<fetch::Blocked>());

        let settings = settings();
        for _ in 0..2 {
            let error = first(&settings, |_, _| -> Result<()> { Err(blocked()) }).unwrap_err();
            assert!(error.is::<fetch::Blocked>());
        }
    }
}
