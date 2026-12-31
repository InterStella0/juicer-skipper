//! Combines picture, voice and transcript into skippable segments. No I/O.

use skipper_core::{Kind, Segment, Signals};

use crate::{captions::Word, motion::FPS};

pub const VERSION: i32 = 1;

/// Typical tile motion below this may be a pause. Slow editor zooms reach about 1.3.
const STILL: f32 = 1.5;
/// Busiest tile motion in a true freeze stays below this; a few moving cars or a
/// subtitle change exceed it.
const FROZEN: f32 = 0.5;
/// Largest 80th/20th percentile ratio of the constant motion made by a slow zoom.
const STEADY: f32 = 1.5;
/// Voice similarity at which the speaker is as likely the target as not.
const VOICE_MIDPOINT: f32 = 0.38;
const VOICE_SLOPE: f32 = 0.05;
/// Cost, in log-likelihood, of changing state. Higher means fewer, longer segments.
const SWITCH_COST: f32 = 5.0;
/// Longest interruption, such as a donation message, that a pause can contain.
const MERGE_GAP: f32 = 5.0;
/// Pauses this close to the end of the video are treated as the outro.
const OUTRO: f32 = 60.0;
const MIN_LENGTH: f32 = 2.0;
/// How long before the reported time a missed pause may have ended. Viewers report up to a
/// minute late, and reports half a minute apart are taken together.
const LOOK_BACK: f32 = 90.0;
/// Confidence factor for videos without captions.
const NO_CAPTIONS: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Source,
    TalkOver,
    PausedTalk,
    PausedQuiet,
}

const STATES: [State; 4] = [
    State::Source,
    State::TalkOver,
    State::PausedTalk,
    State::PausedQuiet,
];

/// Motion of the source picture, one sample per entry.
#[derive(Debug, Clone, Copy)]
pub struct Motion {
    pub typical: f32,
    pub busiest: f32,
}

/// `motion` and `voice` hold one value per sample, `FPS` samples per second.
pub fn segments(motion: &[Motion], voice: &[f32], words: &[Word]) -> Vec<Segment> {
    let still = still(motion);
    let talk: Vec<f32> = (0..voice.len())
        .map(|i| talk_probability(voice, i))
        .collect();
    let states = decode(&still, &talk);

    let mut found = Vec::new();
    for (kind, state) in [
        (Kind::PausedTalk, State::PausedTalk),
        (Kind::TalkOver, State::TalkOver),
    ] {
        let mut spans = spans(&states, state);
        if kind == Kind::PausedTalk {
            for span in &mut spans {
                trim_to_still(span, &still);
            }
            spans = merge(spans, &still, words);
        }
        for (a, b) in spans {
            if seconds(b - a) < MIN_LENGTH {
                continue;
            }
            let picture = mean(still[a..b].iter().map(|s| f32::from(u8::from(*s))));
            let transcript = word_coverage(words, a, b);
            let voice = mean(talk[a..b].iter().copied());
            let mut confidence = match kind {
                Kind::PausedTalk => picture.powf(0.4) * voice.powf(0.4),
                Kind::TalkOver => voice.powf(0.8),
            } * if words.is_empty() {
                NO_CAPTIONS
            } else {
                transcript.max(0.05).powf(0.2)
            };
            // Otherwise this is an outro or a still page rather than a pause.
            if kind == Kind::PausedTalk && !source_resumes(&still, b) {
                confidence *= 0.6;
            }
            found.push(Segment {
                start_ms: ms(a),
                end_ms: ms(b),
                kind,
                confidence: round(confidence),
                signals: Signals {
                    picture: round(picture),
                    transcript: round(transcript),
                    voice: round(voice),
                },
            });
        }
    }
    found.sort_by_key(|s| s.start_ms);
    found
}

/// Where viewers missed a pause that `segments` has nothing for: the longest stretch with a
/// frozen picture shortly before `at_ms`, whoever is talking.
pub fn look(motion: &[Motion], words: &[Word], at_ms: i32) -> Option<Segment> {
    let still = still(motion);
    // Without a voice either way, only the picture decides.
    let states = decode(&still, &vec![0.5; still.len()]);
    let at = sample(at_ms as f32 / 1000.0);
    let from = at.saturating_sub((LOOK_BACK * FPS as f32) as usize);
    let paused: Vec<State> = states
        .into_iter()
        .map(|s| match s {
            State::PausedQuiet => State::PausedTalk,
            other => other,
        })
        .collect();
    let (a, b) = spans(&paused, State::PausedTalk)
        .into_iter()
        .map(|mut span| {
            trim_to_still(&mut span, &still);
            span
        })
        .filter(|(a, b)| *a <= at && *b >= from && seconds(b - a) >= MIN_LENGTH)
        .max_by_key(|(a, b)| b - a)?;
    let picture = mean(still[a..b].iter().map(|s| f32::from(u8::from(*s))));
    Some(Segment {
        start_ms: ms(a),
        end_ms: ms(b),
        kind: Kind::PausedTalk,
        // The API decides what this is worth.
        confidence: 0.5,
        signals: Signals {
            picture: round(picture),
            transcript: round(word_coverage(words, a, b)),
            voice: 0.0,
        },
    })
}

/// Whether the source is paused at each sample, judging by the picture alone:
/// nothing moves at all, or everything drifts at one constant rate (a slow zoom).
fn still(motion: &[Motion]) -> Vec<bool> {
    let calm = calm(motion);
    let mut out = vec![false; calm.len()];
    let mut start = 0;
    while start < calm.len() {
        let len = calm[start..].iter().take_while(|c| **c).count();
        let run = &motion[start..start + len];
        for i in 0..len {
            let near = busiest(run, i, FPS);
            let wide = busiest(run, i, 3 * FPS);
            let steady =
                wide.len() > 2 * FPS && percentile(&wide, 80) <= STEADY * percentile(&wide, 20);
            out[start + i] = percentile(&near, 50) < FROZEN || steady;
        }
        start += len.max(1);
    }
    out
}

/// Low typical motion. One-sample spikes inside a calm stretch are compression
/// refreshes, so they do not count as movement.
fn calm(motion: &[Motion]) -> Vec<bool> {
    let raw: Vec<bool> = motion.iter().map(|m| m.typical < STILL).collect();
    (0..raw.len())
        .map(|i| {
            let spike = i >= 2
                && i + 2 < raw.len()
                && motion[i].typical < 6.0
                && raw[i - 2]
                && raw[i - 1]
                && raw[i + 1]
                && raw[i + 2];
            raw[i] || spike
        })
        .collect()
}

/// Sorted busiest-tile motion within `reach` samples of `i`.
fn busiest(run: &[Motion], i: usize, reach: usize) -> Vec<f32> {
    let window = &run[i.saturating_sub(reach)..(i + reach + 1).min(run.len())];
    let mut v: Vec<f32> = window.iter().map(|m| m.busiest).collect();
    v.sort_by(f32::total_cmp);
    v
}

fn percentile(sorted: &[f32], p: usize) -> f32 {
    sorted.get(sorted.len() * p / 100).copied().unwrap_or(0.0)
}

fn talk_probability(voice: &[f32], i: usize) -> f32 {
    let around = &voice[i.saturating_sub(2)..(i + 3).min(voice.len())];
    let v = mean(around.iter().copied());
    1.0 / (1.0 + (-(v - VOICE_MIDPOINT) / VOICE_SLOPE).exp())
}

/// Most likely state sequence (Viterbi).
fn decode(still: &[bool], talk: &[f32]) -> Vec<State> {
    let n = still.len().min(talk.len());
    let mut score = [0.0f32; 4];
    let mut back = Vec::with_capacity(n);
    for i in 0..n {
        let best = (0..4)
            .max_by(|a, b| score[*a].total_cmp(&score[*b]))
            .unwrap_or(0);
        let mut next = [0.0; 4];
        let mut from = [0usize; 4];
        for (s, state) in STATES.iter().enumerate() {
            let switch = score[best] - SWITCH_COST;
            (from[s], next[s]) = if score[s] >= switch {
                (s, score[s])
            } else {
                (best, switch)
            };
            next[s] += likelihood(*state, still[i], talk[i]);
        }
        score = next;
        back.push(from);
    }
    let mut s = (0..4)
        .max_by(|a, b| score[*a].total_cmp(&score[*b]))
        .unwrap_or(0);
    let mut path = vec![State::Source; n];
    for i in (0..n).rev() {
        path[i] = STATES[s];
        s = back[i][s];
    }
    path
}

fn likelihood(state: State, still: bool, talk: f32) -> f32 {
    let (paused, talking) = match state {
        State::Source => (false, false),
        State::TalkOver => (false, true),
        State::PausedTalk => (true, true),
        State::PausedQuiet => (true, false),
    };
    let picture: f32 = match (paused, still) {
        (true, true) => 0.97,
        (true, false) => 0.03,
        (false, true) => 0.2,
        (false, false) => 0.8,
    };
    let voice = if talking { talk } else { 1.0 - talk };
    picture.ln() + voice.clamp(0.05, 0.95).ln()
}

fn spans(states: &[State], wanted: State) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for i in 0..=states.len() {
        match (states.get(i) == Some(&wanted), start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                out.push((a, i));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// A skip never starts or ends on a moving picture.
fn trim_to_still(span: &mut (usize, usize), still: &[bool]) {
    while span.0 < span.1 && !still[span.0] {
        span.0 += 1;
    }
    while span.0 < span.1 && !still[span.1 - 1] {
        span.1 -= 1;
    }
}

/// Joins neighbours when the picture stays paused in between. Another voice may
/// interrupt briefly; a longer gap must be silent, or it is source narration.
fn merge(spans: Vec<(usize, usize)>, still: &[bool], words: &[Word]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in spans.into_iter().filter(|(a, b)| a < b) {
        if let Some(last) = out.last_mut() {
            let gap = last.1..a;
            let brief = seconds(gap.len()) <= MERGE_GAP;
            let silent = !words.iter().any(|w| gap.contains(&sample(w.at)));
            let paused = still[gap.clone()].iter().filter(|s| **s).count() * 10 >= gap.len() * 8;
            if paused && (brief || silent) {
                last.1 = b;
                continue;
            }
        }
        out.push((a, b));
    }
    out
}

/// The picture moves again within 10 s, and this is not the end of the video.
fn source_resumes(still: &[bool], end: usize) -> bool {
    let moving = still[end..(end + 10 * FPS).min(still.len())]
        .iter()
        .filter(|s| !**s)
        .count();
    moving >= 2 * FPS && seconds(still.len() - end) > OUTRO
}

/// Share of seconds in the span that contain at least one word.
fn word_coverage(words: &[Word], a: usize, b: usize) -> f32 {
    let bins = (b - a).div_ceil(FPS);
    let covered = (0..bins)
        .filter(|n| {
            let from = a + n * FPS;
            words
                .iter()
                .any(|w| (from..from + FPS).contains(&sample(w.at)))
        })
        .count();
    covered as f32 / bins as f32
}

fn sample(at: f32) -> usize {
    (at * FPS as f32) as usize
}
fn seconds(samples: usize) -> f32 {
    samples as f32 / FPS as f32
}
fn ms(sample: usize) -> i32 {
    (sample * 1000 / FPS) as i32
}
fn round(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}
fn mean(v: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = v.fold((0.0, 0), |(s, n), x| (s + x, n + 1));
    if n == 0 { 0.0 } else { sum / n as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a signal from (seconds, value) pieces.
    fn signal(parts: &[(usize, f32)]) -> Vec<f32> {
        parts.iter().flat_map(|(s, v)| vec![*v; s * FPS]).collect()
    }
    /// A picture where every tile moves by the same amount.
    fn picture(parts: &[(usize, f32)]) -> Vec<Motion> {
        signal(parts)
            .into_iter()
            .map(|v| Motion {
                typical: v,
                busiest: v,
            })
            .collect()
    }
    fn words(from: usize, to: usize) -> Vec<Word> {
        (from..to).map(|s| Word { at: s as f32 + 0.5 }).collect()
    }
    fn paused(motion: &[Motion], voice: &[f32], words: &[Word]) -> Vec<(i32, i32)> {
        segments(motion, voice, words)
            .iter()
            .filter(|s| s.kind == Kind::PausedTalk)
            .map(|s| (s.start_ms, s.end_ms))
            .collect()
    }

    #[test]
    fn finds_talking_while_paused() {
        let got = paused(
            &picture(&[(10, 8.0), (10, 0.1), (10, 8.0)]),
            &signal(&[(10, 0.1), (10, 0.6), (10, 0.1)]),
            &words(0, 30),
        );
        assert_eq!(got.len(), 1);
        assert!(
            got[0].0.abs_diff(10_000) <= 500 && got[0].1.abs_diff(20_000) <= 500,
            "{got:?}"
        );
    }

    #[test]
    fn never_skips_a_playing_source() {
        let motion = picture(&[(30, 8.0)]);
        let found = segments(
            &motion,
            &signal(&[(10, 0.1), (10, 0.6), (10, 0.1)]),
            &words(0, 30),
        );
        assert!(found.iter().all(|s| s.kind == Kind::TalkOver));
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn ignores_a_still_shot_with_source_dialogue() {
        let motion = picture(&[(10, 8.0), (10, 0.2), (10, 8.0)]);
        assert!(paused(&motion, &signal(&[(30, 0.15)]), &words(0, 30)).is_empty());
    }

    #[test]
    fn source_dialogue_splits_a_still_stretch() {
        let motion = picture(&[(5, 8.0), (30, 0.1), (5, 8.0)]);
        let voice = signal(&[(5, 0.1), (10, 0.6), (10, 0.1), (10, 0.6), (5, 0.1)]);
        assert_eq!(paused(&motion, &voice, &words(0, 40)).len(), 2);
        // The same gap with nobody speaking is just him thinking.
        let mut quiet = words(0, 14);
        quiet.extend(words(26, 40));
        assert_eq!(paused(&motion, &voice, &quiet).len(), 1);
    }

    #[test]
    fn a_second_look_needs_only_a_frozen_picture() {
        let motion = picture(&[(20, 8.0), (3, 0.1), (20, 8.0), (10, 0.1), (200, 8.0)]);
        let found = |at_ms| look(&motion, &[], at_ms).map(|s| (s.start_ms, s.end_ms));
        let (start, end) = found(60_000).unwrap();
        assert!(
            start.abs_diff(43_000) <= 500 && end.abs_diff(53_000) <= 500,
            "{start} {end}"
        );
        // While he is still paused, and before that pause.
        assert_eq!(found(45_000), Some((start, end)));
        assert!(found(30_000).unwrap().1 <= 23_500);
        // Nothing froze before this, or not recently.
        assert_eq!(found(10_000), None);
        assert_eq!(found(200_000), None);
    }

    #[test]
    fn compression_spikes_do_not_split_a_pause() {
        let mut motion = picture(&[(10, 8.0), (20, 0.1), (10, 8.0)]);
        motion[60].typical = 4.0;
        motion[80].typical = 4.0;
        let voice = signal(&[(10, 0.1), (20, 0.6), (10, 0.1)]);
        assert_eq!(paused(&motion, &voice, &words(0, 40)).len(), 1);
    }

    /// Cars at a red light: most of the picture is still, some of it is not.
    #[test]
    fn a_nearly_still_shot_is_not_a_pause() {
        let mut motion = picture(&[(10, 8.0), (10, 0.3), (10, 8.0)]);
        for (i, m) in motion[40..80].iter_mut().enumerate() {
            m.busiest = [0.7, 2.8, 1.2, 2.1][i % 4];
        }
        let voice = signal(&[(10, 0.1), (10, 0.6), (10, 0.1)]);
        assert!(paused(&motion, &voice, &words(0, 30)).is_empty());
    }

    #[test]
    fn a_slow_zoom_is_still_a_pause() {
        let mut motion = picture(&[(10, 8.0), (20, 0.8), (10, 8.0)]);
        for (i, m) in motion[40..120].iter_mut().enumerate() {
            m.busiest = [3.6, 4.1, 3.9, 4.0][i % 4];
        }
        let voice = signal(&[(10, 0.1), (20, 0.6), (10, 0.1)]);
        assert_eq!(paused(&motion, &voice, &words(0, 40)).len(), 1);
    }
}
