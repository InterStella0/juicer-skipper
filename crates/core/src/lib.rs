//! Types shared by the API and the worker.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Talking while the source video is paused.
    PausedTalk,
    /// Talking while the source video plays.
    TalkOver,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::PausedTalk => "paused_talk",
            Kind::TalkOver => "talk_over",
        }
    }
}

/// How strongly each source of evidence supports a segment, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    pub picture: f64,
    pub transcript: f64,
    pub voice: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start_ms: i32,
    pub end_ms: i32,
    pub kind: Kind,
    pub confidence: f64,
    pub signals: Signals,
}

/// A video handed to a worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub analysis_id: i64,
    pub lease_token: String,
    pub video_id: String,
    /// Channels whose videos may be analysed.
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub title: String,
    pub channel_id: String,
    pub duration_ms: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    Done {
        segments: Vec<Segment>,
    },
    NotReaction,
    /// Not from an allowed channel, or live, or too long.
    NotEligible,
    Failed {
        error: String,
    },
    /// YouTube refused the worker itself, so the video is not to blame.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub detector_version: i32,
    pub video: Option<VideoInfo>,
    pub outcome: Outcome,
}

/// A worker's report together with proof that it still holds the job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeasedReport {
    pub lease_token: String,
    pub report: Report,
}

/// A new upload seen in a channel's feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Upload {
    pub video_id: String,
    pub channel_id: String,
    pub title: String,
}

pub fn is_reaction(title: &str) -> bool {
    title.split(|c: char| !c.is_alphanumeric()).any(|word| {
        ["react", "reacts", "reacting", "reaction", "reactions"]
            .contains(&word.to_lowercase().as_str())
    })
}

pub fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_rule() {
        assert!(is_reaction("Grand Death Auto | xQc Reacts"));
        assert!(!is_reaction("xQc Builds a Nuclear Reactor"));
    }

    #[test]
    fn video_ids() {
        assert!(is_video_id("xeEUPV25hcI"));
        assert!(!is_video_id("xeEUPV25hc"));
        assert!(!is_video_id("--exec=rm x"));
        assert!(!is_video_id("../../../etc"));
    }
}
