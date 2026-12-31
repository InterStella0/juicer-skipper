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
    /// Sources that refused this computer the last time they were asked.
    pub resting: RefCell<HashMap<Source, Rest>>,
}

#[derive(Debug, Clone, Copy)]
pub struct Rest {
    /// When it may be asked again.
    until: Instant,
    /// How often it refused in a row.
    refusals: usize,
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

impl Settings {
    /// How long until any source may be asked.
    pub fn rest_left(&self) -> Duration {
        let resting = self.resting.borrow();
        let left = |source| match resting.get(source) {
            Some(rest) => rest.until.saturating_duration_since(Instant::now()),
            None => Duration::ZERO,
        };
        self.sources.iter().map(left).min().unwrap_or_default()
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

/// `channels` limits which channels are analysed; empty allows any. With `look_ms`, only looks
/// for a pause that viewers missed shortly before that time.
pub fn analyse(
    settings: &Settings,
    id: &str,
    channels: &[Channel],
    look_ms: Option<i32>,
) -> Report {
    let mut report = Report {
        detector_version: detect::VERSION,
        video: None,
        outcome: Outcome::NotEligible,
    };
    report.outcome = run(settings, id, channels, look_ms, &mut report).unwrap_or_else(|e| {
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
    look_ms: Option<i32>,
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
    if let Some(at) = look_ms {
        return Ok(Outcome::Done {
            segments: detect::look(&motion, &media.words, at)
                .into_iter()
                .collect(),
        });
    }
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
        let last = settings.resting.borrow().get(&source).copied();
        if last.is_some_and(|rest| Instant::now() < rest.until) {
            continue;
        }
        let dir = tempfile::Builder::new()
            .prefix("video-")
            .tempdir_in(&settings.scratch)
            .context("creating a scratch directory")?;
        let got = get(source, dir);
        if !matches!(&got, Err(e) if e.is::<fetch::Blocked>()) {
            settings.resting.borrow_mut().remove(&source);
        }
        let error = match got {
            Ok(got) => return Ok(got),
            Err(error) => error,
        };
        eprintln!("{}: {error:#}", source.name());
        if error.is::<fetch::Blocked>() {
            let refusals = last.map_or(0, |rest| rest.refusals) + 1;
            let until = Instant::now() + rest(source, refusals);
            let rest = Rest { until, refusals };
            settings.resting.borrow_mut().insert(source, rest);
            // Any other failure says more about the video.
            failure.get_or_insert(error);
        } else {
            failure = Some(error);
        }
    }
    Err(failure.unwrap_or_else(|| fetch::Blocked("every source").into()))
}

/// How long to leave a source alone after it refused `refusals` times in a row. Asking
/// YouTube again soon makes it worse.
fn rest(source: Source, refusals: usize) -> Duration {
    let hours = match (source, refusals) {
        (Source::Site(_), _) => 1,
        (Source::Youtube, ..=1) => 24,
        (Source::Youtube, 2) => 48,
        (Source::Youtube, _) => 7 * 24,
    };
    Duration::from_secs(hours * 3600)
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
    fn waits_only_for_the_first_source_to_be_ready() {
        let settings = settings();
        assert_eq!(settings.rest_left(), Duration::ZERO);
        first(&settings, |_, _| -> Result<()> { Err(blocked()) }).unwrap_err();
        let left = settings.rest_left().as_secs();
        assert!((3500..=3600).contains(&left), "{left}");
    }

    #[test]
    fn leaves_youtube_alone_for_longer_each_time() {
        let settings = settings();
        let left = || {
            let until = settings.resting.borrow()[&Source::Youtube].until;
            (until - Instant::now()).as_secs().div_ceil(3600)
        };
        let wake = || {
            for rest in settings.resting.borrow_mut().values_mut() {
                rest.until = Instant::now();
            }
        };
        for hours in [24, 48, 168, 168] {
            first(&settings, |_, _| -> Result<()> { Err(blocked()) }).unwrap_err();
            assert_eq!(left(), hours);
            wake();
        }
        // An answer, even a bad one, ends the row.
        first(&settings, |_, _| -> Result<()> {
            Err(anyhow::anyhow!("no such video"))
        })
        .unwrap_err();
        first(&settings, |_, _| -> Result<()> { Err(blocked()) }).unwrap_err();
        assert_eq!(left(), 24);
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
