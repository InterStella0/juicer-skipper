//! YouTube automatic captions (json3): word times.

use anyhow::{Context, Result};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// Seconds from the start of the video.
    pub at: f32,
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
