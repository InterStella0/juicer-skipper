mod captions;
mod detect;
mod motion;
mod voice;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

const MODEL: &str = "data/models/nemo_en_titanet_small.onnx";
const VOICEPRINT: &str = "data/voiceprint.txt";

/// Typical (median) and busiest (90th percentile) tile motion in the right half
/// of the picture, which is never facecam or chat.
fn source_motion(sample: &motion::TileMotion) -> (f32, f32) {
    let mut v: Vec<f32> = (0..motion::TILES)
        .filter(|t| t % motion::COLS >= 8)
        .map(|t| sample[t])
        .collect();
    v.sort_by(f32::total_cmp);
    (v[v.len() / 2], v[v.len() * 9 / 10])
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        // Seconds of a stretch where only the target speaker is talking.
        ["enrol", dir, from, to] => {
            let audio = voice::load(&PathBuf::from(dir).join("audio.wav"))?;
            let samples = audio.len() * motion::FPS / voice::RATE;
            let e = voice::embeddings(Path::new(MODEL), &audio, &vec![true; samples])?;
            voice::save(
                Path::new(VOICEPRINT),
                &voice::enrol(&e, from.parse()?, to.parse()?)?,
            )
        }
        // The slow measurements are saved separately, so each can be redone alone.
        ["picture", dir] => {
            let mut csv = String::from("typical,busiest\n");
            for sample in &motion::measure(&Path::new(dir).join("video.mp4"))? {
                let (typical, busiest) = source_motion(sample);
                csv += &format!("{typical:.3},{busiest:.3}\n");
            }
            Ok(std::fs::write(Path::new(dir).join("picture.csv"), csv)?)
        }
        // With "near-pauses", skips parts that cannot be a pause. Much faster, but
        // talking over the source is then not detected.
        ["voice", dir, scope @ ..] => {
            let audio = voice::load(&Path::new(dir).join("audio.wav"))?;
            let samples = audio.len() * motion::FPS / voice::RATE;
            let mut wanted = vec![true; samples];
            if scope == ["near-pauses"] {
                wanted = detect::near_pauses(&read_picture(Path::new(dir))?);
                wanted.resize(samples, false);
            }
            let e = voice::embeddings(Path::new(MODEL), &audio, &wanted)?;
            let same = voice::similarity(&e, &voice::read(Path::new(VOICEPRINT))?, samples);
            let csv: String = same.iter().map(|v| format!("{v:.3}\n")).collect();
            Ok(std::fs::write(
                Path::new(dir).join("voice.csv"),
                format!("similarity\n{csv}"),
            )?)
        }
        ["is-reaction", dir] => {
            let info = std::fs::read_to_string(Path::new(dir).join("info.json"))?;
            let info: Value = serde_json::from_str(&info)?;
            println!(
                "{}",
                is_reaction(info["title"].as_str().context("video has no title")?)
            );
            Ok(())
        }
        // Reads the saved measurements, so rules can be tuned without re-analysing.
        ["detect", dir] => detect(Path::new(dir)),
        _ => bail!(
            "usage: worker enrol <dir> <from-s> <to-s> | picture <dir> | voice <dir> | detect <dir>"
        ),
    }
}

fn is_reaction(title: &str) -> bool {
    title.split(|c: char| !c.is_alphanumeric()).any(|w| {
        ["react", "reacts", "reacting", "reaction", "reactions"]
            .contains(&w.to_lowercase().as_str())
    })
}

fn read_picture(dir: &Path) -> Result<Vec<detect::Motion>> {
    std::fs::read_to_string(dir.join("picture.csv"))
        .context("reading picture.csv")?
        .lines()
        .skip(1)
        .map(|line| {
            let (typical, busiest) = line.split_once(',').context("bad picture.csv")?;
            Ok(detect::Motion {
                typical: typical.parse()?,
                busiest: busiest.parse()?,
            })
        })
        .collect()
}

fn detect(dir: &Path) -> Result<()> {
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name)).with_context(|| format!("reading {name}"))
    };
    let info: Value = serde_json::from_str(&read("info.json")?)?;
    let title = info["title"].as_str().context("video has no title")?;
    let mut result = json!({
        "videoId": info["id"], "title": title,
        "durationMs": info["duration"].as_f64().unwrap_or(0.0) as u64 * 1000,
        "detectorVersion": detect::VERSION,
        "status": "not_reaction", "segments": [],
    });
    if is_reaction(title) {
        let motion = read_picture(dir)?;
        let voice = read("voice.csv")?
            .lines()
            .skip(1)
            .map(|line| line.parse().context("bad voice.csv"))
            .collect::<Result<Vec<f32>>>()?;
        let words = captions::parse(&read("captions.en-orig.json3")?)?;
        result["status"] = "done".into();
        result["segments"] = serde_json::to_value(detect::segments(&motion, &voice, &words))?;
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_reaction;

    #[test]
    fn title_rule() {
        assert!(is_reaction("Grand Death Auto | xQc Reacts"));
        assert!(!is_reaction("xQc Builds a Nuclear Reactor"));
    }
}
