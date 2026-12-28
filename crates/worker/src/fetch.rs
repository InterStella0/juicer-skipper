//! Everything that contacts YouTube. Swap this module to change the media source.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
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

/// `timeout` bounds a stalled download; the id follows `--` so it is never an option.
fn yt_dlp(id: &str, seconds: u32) -> Result<Command> {
    if !is_video_id(id) {
        bail!("not a YouTube video id");
    }
    let mut command = Command::new("timeout");
    command.arg(seconds.to_string()).args([
        "yt-dlp",
        "--ignore-config",
        "--quiet",
        "--no-warnings",
        "--no-progress",
        "--no-playlist",
    ]);
    Ok(command)
}

pub fn info(id: &str) -> Result<Info> {
    #[derive(Deserialize)]
    struct Raw {
        title: String,
        channel_id: String,
        duration: Option<f64>,
        live_status: Option<String>,
    }
    let output = yt_dlp(id, 120)?
        .args(["--skip-download", "--print"])
        .arg("%(.{title,channel_id,duration,live_status})j")
        .args(["--", id])
        .output()
        .context("running yt-dlp")?;
    if !output.status.success() {
        bail!("yt-dlp: {}", last_line(&output.stderr));
    }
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

/// Downloads audio, low-resolution video and captions at the same time.
pub fn media(id: &str, dir: &Path) -> Result<Media> {
    let start = |args: &[&str]| -> Result<_> {
        yt_dlp(id, 1200)?
            .args(args)
            .args(["--", id])
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("running yt-dlp")
    };
    let audio = start(&[
        "-f",
        "ba[ext=m4a]/ba",
        "-o",
        "audio.%(ext)s",
        "-x",
        "--audio-format",
        "wav",
        "--postprocessor-args",
        "ExtractAudio:-ac 1 -ar 16000",
    ])?;
    let video = start(&[
        "-f",
        "bv[height<=360][vcodec^=avc1]/bv[height<=360]",
        "-o",
        "video.%(ext)s",
        "--remux-video",
        "mp4",
    ])?;
    let captions = start(&[
        "--skip-download",
        "--write-auto-subs",
        "--sub-langs",
        "en-orig",
        "--sub-format",
        "json3",
        "-o",
        "captions.%(ext)s",
    ])?;
    // Wait for all three before failing, so none outlives the scratch directory.
    let (audio, video, captions) = (
        audio.wait_with_output(),
        video.wait_with_output(),
        captions.wait_with_output(),
    );
    for (name, result) in [("audio", audio?), ("video", video?)] {
        if !result.status.success() {
            bail!("{name} download: {}", last_line(&result.stderr));
        }
    }
    let captions = captions?;
    if !captions.status.success() {
        eprintln!("{id}: no captions: {}", last_line(&captions.stderr));
    }
    let file = dir.join("captions.en-orig.json3");
    Ok(Media {
        audio: dir.join("audio.wav"),
        video: dir.join("video.mp4"),
        captions: file.exists().then_some(file),
    })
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
        assert!(yt_dlp("--exec=true", 1).is_err());
    }
}
