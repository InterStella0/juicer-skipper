//! Downloader websites, for computers that YouTube refuses. `sites.py` asks them in Chrome.

use std::{fs::File, io::Read, path::Path, process::Command, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use skipper_core::VideoInfo;
use ureq::http::Uri;

use crate::{
    captions::{self, Line},
    fetch::{Blocked, Channel, Info, Media, last_line, to_wav, video},
};

const SCRIPT: &str = include_str!("sites.py");
const RESULT_PREFIX: &str = "SITE_RESULT ";
/// The script's exit code when the site is the problem, not the video.
const REFUSED: i32 = 3;
/// Written by `info` and read by `media`.
const FOUND: &str = "found.json";
const MAX_FILE: u64 = 4 << 30;
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Site {
    Savefrom,
    Turboscribe,
    Ytsave,
}

impl Site {
    pub fn name(self) -> &'static str {
        match self {
            Site::Savefrom => "savefrom",
            Site::Turboscribe => "turboscribe",
            Site::Ytsave => "ytsave",
        }
    }

    /// Where its files are. Links to anywhere else are refused, so that a site
    /// cannot point the worker at the network it runs in.
    fn hosts(self) -> &'static [&'static str] {
        match self {
            Site::Savefrom | Site::Turboscribe => &["googlevideo.com"],
            Site::Ytsave => &[
                "iamworker.com",
                "glworker.com",
                "workercdn.com",
                "ytcontent.com",
                "ytcontent.net",
                "cdn4.app",
            ],
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Found {
    /// Missing, like the channel, if the site does not say.
    #[serde(default)]
    title: String,
    channel_id: Option<String>,
    /// Seconds. 0 for a live stream.
    duration: i32,
    /// Picture and sound in one file.
    url: String,
    /// Automatic English captions: a link to WebVTT, or the lines themselves.
    captions: Option<String>,
    lines: Option<Vec<Line>>,
    /// The links only work for the browser that got them.
    user_agent: String,
}

/// Saves the links the site gives in `dir`, for `media` to use.
pub fn info(site: Site, id: &str, dir: &Path, channels: &[Channel]) -> Result<Info> {
    // Only ytsave.to says whose video it is, so YouTube is asked for that. It comes
    // first because it is also the quickest way to find out that a video is gone.
    let public = match site {
        Site::Savefrom | Site::Turboscribe => Some(public_details(id)?),
        Site::Ytsave => None,
    };
    let mut found = ask(site, id, dir)?;
    if let Some((title, handle)) = public {
        found.title = title;
        found.channel_id = Some(channel_id(handle, channels));
    }
    std::fs::write(dir.join(FOUND), serde_json::to_vec(&found)?).context("saving the links")?;
    Ok(Info {
        live: found.duration == 0,
        video: VideoInfo {
            title: found.title,
            channel_id: found
                .channel_id
                .context("the site did not name the channel")?,
            duration_ms: found.duration.saturating_mul(1000),
        },
    })
}

pub fn media(site: Site, dir: &Path) -> Result<Media> {
    let found: Found = serde_json::from_slice(&std::fs::read(dir.join(FOUND))?)?;
    let file = dir.join("both.media");
    download(site, &found.url, &found.user_agent, &file).context("download")?;
    let words = match (found.lines, found.captions) {
        (Some(lines), _) => captions::spread(&lines),
        (None, Some(url)) => {
            let file = dir.join("captions.vtt");
            let text = download(site, &url, &found.user_agent, &file)
                .and_then(|()| Ok(std::fs::read_to_string(file)?));
            text.map(|vtt| captions::parse_vtt(&vtt))
                .unwrap_or_else(|e| {
                    eprintln!("no captions: {e:#}");
                    Vec::new()
                })
        }
        (None, None) => Vec::new(),
    };
    Ok(Media {
        audio: to_wav(&file)?,
        video: file,
        words,
    })
}

fn ask(site: Site, id: &str, dir: &Path) -> Result<Found> {
    // `timeout` also stops Chrome, which is in the same process group.
    let output = Command::new("timeout")
        .args(["--kill-after=10", "900", "python3", "-c", SCRIPT])
        .args([site.name(), video(id)?])
        // The pages are not trusted, so they get no tokens. Leftovers go with `dir`.
        .env_clear()
        .envs(std::env::vars_os().filter(|(name, _)| name == "PATH" || name == "HOME"))
        .env("TMPDIR", dir)
        .current_dir(dir)
        .output()
        .context("starting the browser")?;
    if !output.status.success() {
        let error = anyhow::anyhow!("{}", last_line(&output.stderr));
        return Err(match output.status.code() {
            Some(REFUSED) => error.context(Blocked(site.name())),
            _ => error,
        });
    }
    // Such as why there are no captions.
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// seleniumbase may print lines of its own around the result.
fn parse(stdout: &str) -> Result<Found> {
    let line = stdout
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(RESULT_PREFIX))
        .context("the browser gave no result")?;
    serde_json::from_str(line).context("reading the browser's result")
}

/// The title and the channel's handle, from the public address that link previews use.
fn public_details(id: &str) -> Result<(String, String)> {
    #[derive(Deserialize)]
    struct Raw {
        title: String,
        author_url: String,
    }
    let raw: Raw = ureq::get("https://www.youtube.com/oembed")
        .query("format", "json")
        .query(
            "url",
            format!("https://www.youtube.com/watch?v={}", video(id)?),
        )
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .context("asking YouTube whose video it is")?
        .body_mut()
        .read_json()?;
    let handle = raw.author_url.rsplit('/').next().unwrap_or_default();
    Ok((raw.title, handle.to_owned()))
}

/// The handle itself if it is not one of `channels`, which then makes the video not eligible.
fn channel_id(handle: String, channels: &[Channel]) -> String {
    channels
        .iter()
        .find(|c| c.handle.eq_ignore_ascii_case(&handle))
        .map_or(handle, |c| c.id.clone())
}

fn download(site: Site, url: &str, user_agent: &str, to: &Path) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(1200)))
        // Followed below, so that every address is checked.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(user_agent)
        .build()
        .into();
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        ensure!(
            allowed(site, &url),
            "{} links to an unexpected address",
            site.name()
        );
        let mut response = agent.get(&url).call()?;
        if response.status().is_redirection() {
            let next = response.headers().get("location");
            url = next.context("redirect to nowhere")?.to_str()?.to_owned();
            continue;
        }
        let body = response.body_mut().with_config().limit(MAX_FILE).reader();
        let size = std::io::copy(&mut body.take(MAX_FILE), &mut File::create(to)?)?;
        ensure!(size > 0, "the file is empty");
        return Ok(());
    }
    bail!("too many redirects")
}

fn allowed(site: Site, url: &str) -> bool {
    let Ok(url) = url.parse::<Uri>() else {
        return false;
    };
    let host = url.host().unwrap_or_default();
    url.scheme_str() == Some("https")
        && url.port_u16().is_none_or(|port| port == 443)
        && site.hosts().iter().any(|allowed| {
            host.strip_suffix(allowed)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_result_among_other_output() {
        let found = parse(concat!(
            "Chrome started\n",
            r#"SITE_RESULT {"title":"A","duration":61,"url":"https://a","captions":null,"user_agent":"B"}"#,
            "\nbye\n"
        ))
        .unwrap();
        assert_eq!((found.duration, found.channel_id), (61, None));
        assert!(parse("Chrome started\n").is_err());
    }

    #[test]
    fn only_downloads_from_the_sites_file_hosts() {
        let ok = |url| allowed(Site::Savefrom, url);
        assert!(ok(
            "https://rr1---sn-a.googlevideo.com/videoplayback?a=%2C&b=c"
        ));
        for bad in [
            "http://rr1.googlevideo.com/",
            "https://googlevideo.com.example.com/",
            "https://notgooglevideo.com/",
            "https://googlevideo.com@10.0.0.1/",
            "https://googlevideo.com:8080/",
            "https://files.workercdn.com/",
            "file:///etc/passwd",
            "/relative",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        assert!(allowed(Site::Ytsave, "https://files.workercdn.com/w/a"));
    }

    #[test]
    fn names_a_channel_by_its_handle() {
        let channels = [Channel {
            id: "UC1".into(),
            handle: "@xqcow".into(),
        }];
        assert_eq!(channel_id("@xQcOW".into(), &channels), "UC1");
        assert_eq!(channel_id("@other".into(), &channels), "@other");
    }
}
