//! Everything that contacts YouTube. Swap this module to change the media source.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use skipper_core::{Upload, VideoInfo, is_video_id};

pub struct Media {
    pub audio: PathBuf,
    pub video: PathBuf,
    /// Missing when the video has no automatic captions.
    pub captions: Option<PathBuf>,
}

pub struct Info {
    pub video: VideoInfo,
    pub live: bool,
}

/// Written by `info` and read by `media`.
const INFO: &str = "info.json";

/// `timeout` bounds a stalled download.
fn yt_dlp(seconds: u32) -> Command {
    let mut command = Command::new("timeout");
    command.arg(seconds.to_string()).args([
        "yt-dlp",
        "--ignore-config",
        "--quiet",
        "--no-warnings",
        "--no-progress",
        "--no-playlist",
    ]);
    command
}

fn video(id: &str) -> Result<&str> {
    ensure!(is_video_id(id), "not a YouTube video id");
    Ok(id)
}

/// Saves everything yt-dlp learns about the video in `dir`, for `media` to use.
pub fn info(id: &str, dir: &Path) -> Result<Info> {
    #[derive(Deserialize)]
    struct Raw {
        title: String,
        channel_id: String,
        duration: Option<f64>,
        live_status: Option<String>,
    }
    let output = yt_dlp(120)
        .args(["--skip-download", "--dump-single-json", "--", video(id)?])
        .output()
        .context("running yt-dlp")?;
    check("details", &output)?;
    std::fs::write(dir.join(INFO), &output.stdout).context("saving video details")?;
    let raw: Raw = serde_json::from_slice(&output.stdout).context("reading video details")?;
    Ok(Info {
        video: VideoInfo {
            title: raw.title,
            channel_id: raw.channel_id,
            duration_ms: (raw.duration.unwrap_or(0.0) * 1000.0) as i32,
        },
        live: !matches!(
            raw.live_status.as_deref(),
            None | Some("not_live" | "was_live")
        ),
    })
}

/// Downloads audio, low-resolution video and captions one after another, without
/// asking YouTube about the video again.
pub fn media(dir: &Path) -> Result<Media> {
    let output = yt_dlp(1200)
        .args(["--load-info-json", INFO])
        .args([
            "-f",
            "ba[ext=m4a]/ba,bv[height<=360][vcodec^=avc1]/bv[height<=360]",
        ])
        // Audio is "none.media". Only the codec will do: tracks inherit other details.
        .args(["-o", "%(vcodec)s.media"])
        .args(["--write-auto-subs", "--sub-langs", "en-orig"])
        .args(["--sub-format", "json3", "-o", "subtitle:captions.%(ext)s"])
        // Otherwise missing captions make yt-dlp ask YouTube about the video again.
        .args(["--sleep-requests", "1", "--ignore-errors"])
        .current_dir(dir)
        .output()
        .context("running yt-dlp")?;
    let (audio, video): (Vec<_>, Vec<_>) = std::fs::read_dir(dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "media"))
        .partition(|path| path.file_stem().is_some_and(|name| name == "none"));
    // Captions are optional, so failing to get only those is not an error.
    let (Some(audio), Some(video)) = (audio.first(), video.first()) else {
        check("download", &output)?;
        bail!("download: yt-dlp left no audio or no video");
    };
    let captions = dir.join("captions.en-orig.json3");
    if !captions.exists() {
        eprintln!("no captions: {}", last_line(&output.stderr));
    }
    Ok(Media {
        audio: to_wav(audio)?,
        video: video.clone(),
        captions: captions.exists().then_some(captions),
    })
}

fn to_wav(audio: &Path) -> Result<PathBuf> {
    let wav = audio.with_extension("wav");
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(audio)
        .args(["-ac", "1", "-ar", "16000"])
        .arg(&wav)
        .output()
        .context("starting ffmpeg")?;
    ensure!(
        output.status.success(),
        "converting audio: {}",
        last_line(&output.stderr)
    );
    Ok(wav)
}

/// YouTube refused this address, not one video. Asking again soon makes it worse.
#[derive(Debug)]
pub struct Blocked;

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("YouTube refuses this address")
    }
}
impl std::error::Error for Blocked {}

fn check(what: &str, output: &Output) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let error = last_line(&output.stderr);
    if is_block(&String::from_utf8_lossy(&output.stderr)) {
        return Err(anyhow::Error::new(Blocked).context(format!("{what}: {error}")));
    }
    bail!("{what}: {error}")
}

fn is_block(stderr: &str) -> bool {
    ["not a bot", "HTTP Error 429", "rate-limited by YouTube"]
        .iter()
        .any(|sign| stderr.contains(sign))
}

/// Recent uploads from the channel's public feed.
pub fn uploads(channel_id: &str) -> Result<Vec<Upload>> {
    let feed = ureq::get("https://www.youtube.com/feeds/videos.xml")
        .query("channel_id", channel_id)
        .call()?
        .body_mut()
        .read_to_string()?;
    parse_feed(&feed, channel_id)
}

fn parse_feed(xml: &str, channel_id: &str) -> Result<Vec<Upload>> {
    let doc = roxmltree::Document::parse(xml).context("feed is not XML")?;
    let text = |entry: roxmltree::Node, name: &str| {
        entry
            .children()
            .find(|n| n.tag_name().name() == name)?
            .text()
            .map(str::to_owned)
    };
    Ok(doc
        .descendants()
        .filter(|n| n.tag_name().name() == "entry")
        .filter_map(|entry| {
            Some(Upload {
                video_id: text(entry, "videoId").filter(|id| is_video_id(id))?,
                channel_id: channel_id.to_owned(),
                title: text(entry, "title")?,
            })
        })
        .collect())
}

fn last_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .rfind(|l| !l.trim().is_empty())
        .unwrap_or("no details")
        .chars()
        .take(300)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_feed() {
        let xml = r#"<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns="http://www.w3.org/2005/Atom">
            <title>xQc</title>
            <entry><yt:videoId>xeEUPV25hcI</yt:videoId><title>A &amp; B | xQc Reacts</title></entry>
            <entry><yt:videoId>bad id</yt:videoId><title>Ignored</title></entry></feed>"#;
        let got = parse_feed(xml, "UC1").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "A & B | xQc Reacts");
    }

    #[test]
    fn refuses_anything_but_a_video_id() {
        assert!(video("--exec=true").is_err());
    }

    #[test]
    fn tells_a_block_from_a_broken_video() {
        assert!(is_block(
            "ERROR: [youtube] xeEUPV25hcI: Sign in to confirm you’re not a bot. Use --cookies"
        ));
        assert!(!is_block("ERROR: [youtube] xeEUPV25hcI: Video unavailable"));
        assert!(!is_block(
            "ERROR: unable to download video data: HTTP Error 403: Forbidden"
        ));
    }
}
