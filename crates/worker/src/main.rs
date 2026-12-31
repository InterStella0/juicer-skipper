mod captions;
mod detect;
mod fetch;
mod motion;
mod pipeline;
mod service;
mod sites;
mod voice;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let settings = pipeline::Settings::from_env()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["run"] => service::run(&settings),
        ["analyze", id] => {
            let report = pipeline::analyse(&settings, id, &[], None);
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        ["look", id, at] => {
            let at = at.parse::<i32>()? * 1000;
            let report = pipeline::analyse(&settings, id, &[], Some(at));
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        ["enrol", id, from, to] => pipeline::enrol(&settings, id, from.parse()?, to.parse()?),
        _ => bail!(
            "usage: worker run | analyze <video-id> | look <video-id> <at-s> | enrol <video-id> <from-s> <to-s>"
        ),
    }
}
