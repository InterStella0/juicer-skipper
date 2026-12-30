//! YouTube's official API, asked only who made a video and what it is called.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Clone)]
pub struct Youtube {
    pub key: String,
    /// Another address only in tests.
    pub url: String,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub title: String,
    pub channel_id: String,
}

impl Youtube {
    pub const URL: &str = "https://www.googleapis.com/youtube/v3";

    /// `None` if there is no such public video. Costs 1 of the 10,000 units a key has each day.
    pub async fn details(&self, video: &str) -> Result<Option<Details>> {
        // The key goes in a header, because addresses end up in error messages.
        let request = ureq::get(format!("{}/videos", self.url))
            .query("part", "snippet")
            .query("fields", "items(snippet(title,channelId))")
            .query("id", video)
            .header("X-Goog-Api-Key", &self.key)
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build();
        let text = tokio::task::spawn_blocking(move || {
            request
                .call()?
                .body_mut()
                .read_to_string()
                .map_err(anyhow::Error::from)
        })
        .await?
        .context("asking YouTube's API")?;
        parse(&text)
    }
}

fn parse(json: &str) -> Result<Option<Details>> {
    #[derive(Deserialize)]
    struct Item {
        snippet: Details,
    }
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        items: Vec<Item>,
    }
    let reply: Reply = serde_json::from_str(json).context("reading YouTube's answer")?;
    Ok(reply.items.into_iter().next().map(|item| item.snippet))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_answer() {
        let found = r#"{"items":[{"snippet":{"title":"A | xQc Reacts","channelId":"UC1"}}]}"#;
        let details = parse(found).unwrap().unwrap();
        assert_eq!(
            (&*details.title, &*details.channel_id),
            ("A | xQc Reacts", "UC1")
        );
        assert_eq!(parse(r#"{"items":[]}"#).unwrap(), None);
        assert_eq!(parse("{}").unwrap(), None);
        assert!(parse("<html>").is_err());
    }
}
