//! Word times from YouTube's automatic captions. The downloader sites pass them on in other formats.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// Seconds from the start of the video.
    pub at: f32,
}

/// A caption without word times. A blank one marks where the line before it ends.
#[derive(Debug, Serialize, Deserialize)]
pub struct Line {
    pub start_ms: f32,
    pub text: String,
}

/// Spreads the words of each line evenly until the next one starts.
pub fn spread(lines: &[Line]) -> Vec<Word> {
    /// The last line has no end, and a line before a long silence may not either.
    const LONGEST: f32 = 5.0;
    let mut words = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let start = line.start_ms / 1000.0;
        let end = lines.get(i + 1).map_or(f32::MAX, |l| l.start_ms / 1000.0);
        let count = line.text.split_whitespace().count();
        let step = (end - start).clamp(0.0, LONGEST) / count.max(1) as f32;
        words.extend((0..count).map(|n| Word {
            at: start + n as f32 * step,
        }));
    }
    words
}

/// The last line of a cue is new, and its words after the first carry their own times:
/// `Hey,<00:00:05.960><c> how's</c>`. The line above repeats the previous cue.
pub fn parse_vtt(vtt: &str) -> Vec<Word> {
    let mut words = Vec::new();
    for cue in vtt.replace("\r\n", "\n").split("\n\n") {
        let mut lines = cue.lines().skip_while(|l| !l.contains(" --> "));
        let start = lines
            .next()
            .and_then(|l| time(l.split_whitespace().next()?));
        let (Some(start), Some(text)) = (start, lines.nth(1)) else {
            continue;
        };
        for (i, part) in text.split('<').enumerate() {
            let (tag, word) = part.split_once('>').unwrap_or(("", part));
            if i == 0 && !word.trim().is_empty() {
                words.push(Word { at: start });
            }
            words.extend(time(tag).map(|at| Word { at }));
        }
    }
    words
}

/// "01:02:03.456" in seconds.
fn time(clock: &str) -> Option<f32> {
    let mut parts = clock.splitn(3, ':').map(|p| p.parse::<f32>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    Some(h * 3600.0 + m * 60.0 + s)
}

pub fn parse(json: &str) -> Result<Vec<Word>> {
    let root: Value = serde_json::from_str(json).context("captions are not JSON")?;
    let mut words = Vec::new();
    for event in root["events"]
        .as_array()
        .context("captions have no events")?
    {
        let start = event["tStartMs"].as_f64().unwrap_or(0.0);
        for seg in event["segs"].as_array().into_iter().flatten() {
            let text = seg["utf8"].as_str().unwrap_or("").trim();
            if !text.is_empty() {
                let at = (start + seg["tOffsetMs"].as_f64().unwrap_or(0.0)) / 1000.0;
                words.push(Word { at: at as f32 });
            }
        }
    }
    words.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_word_times_from_vtt() {
        let vtt = "WEBVTT\nKind: captions\n\n\
            00:00:05.840 --> 00:00:06.710 align:start position:0%\n \n\
            Hey,<00:00:05.960><c> how's</c><00:00:06.079><c> it</c>\n\n\
            00:00:06.710 --> 00:00:06.720 align:start position:0%\nHey, how's it\n \n\n\
            01:00:06.720 --> 01:00:07.549 align:start position:0%\nHey, how's it\nGood.\n";
        let at: Vec<f32> = parse_vtt(vtt).iter().map(|w| w.at).collect();
        assert_eq!(at, [5.84, 5.96, 6.079, 3606.72]);
    }

    #[test]
    fn spreads_words_over_their_line() {
        let line = |start_ms, text: &str| Line {
            start_ms,
            text: text.into(),
        };
        let lines = [line(1000.0, "a b"), line(2000.0, "\n"), line(9000.0, "c d")];
        let at: Vec<f32> = spread(&lines).iter().map(|w| w.at).collect();
        assert_eq!(at, [1.0, 1.5, 9.0, 11.5]);
    }
}
