//! What YouTube says about videos and channels: its official API, and the channels' public feeds.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, de::DeserializeOwned};
use skipper_core::is_video_id;

/// As many as a feed has.
const LATEST: &str = "15";

/// Each call costs 1 of the 10,000 units a key has per day.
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

#[derive(Debug, PartialEq)]
pub struct Upload {
    pub video_id: String,
    pub title: String,
}

impl Youtube {
    pub const URL: &str = "https://www.googleapis.com/youtube/v3";

    /// `None` if there is no such public video.
    pub async fn details(&self, video: &str) -> Result<Option<Details>> {
        let query = [
            ("part", "snippet"),
            ("fields", "items(snippet(title,channelId))"),
            ("id", video),
        ];
        let found = items(&self.get("videos", &query).await?)?;
        Ok(found.into_iter().next())
    }

    /// The channel's newest videos.
    pub async fn uploads(&self, channel: &str) -> Result<Vec<Upload>> {
        // Every channel has a playlist of its uploads, whose ID differs only in this.
        let playlist = channel.replacen("UC", "UU", 1);
        let query = [
            ("part", "snippet"),
            ("fields", "items(snippet(title,resourceId/videoId))"),
            ("maxResults", LATEST),
            ("playlistId", &playlist),
        ];
        parse_uploads(&self.get("playlistItems", &query).await?)
    }

    async fn get(&self, what: &str, query: &[(&str, &str)]) -> Result<String> {
        // The key goes in a header, because addresses end up in error messages.
        let request = ureq::get(format!("{}/{what}", self.url))
            .query_pairs(query.iter().copied())
            .header("X-Goog-Api-Key", &self.key);
        read(request).await.context("asking YouTube's API")
    }
}

/// The channel's newest videos, from its public feed.
pub async fn feed(channel: &str) -> Result<Vec<Upload>> {
    let request =
        ureq::get("https://www.youtube.com/feeds/videos.xml").query("channel_id", channel);
    parse_feed(&read(request).await.context("reading the feed")?)
}

async fn read(request: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<String> {
    let request = request
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build();
    let text = tokio::task::spawn_blocking(move || request.call()?.body_mut().read_to_string());
    Ok(text.await??)
}

fn items<T: DeserializeOwned>(json: &str) -> Result<Vec<T>> {
    #[derive(Deserialize)]
    struct Item<T> {
        snippet: T,
    }
    #[derive(Deserialize)]
    struct Reply<T> {
        #[serde(default = "Vec::new")]
        items: Vec<Item<T>>,
    }
    let reply: Reply<T> = serde_json::from_str(json).context("reading YouTube's answer")?;
    Ok(reply.items.into_iter().map(|item| item.snippet).collect())
}

fn parse_uploads(json: &str) -> Result<Vec<Upload>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Resource {
        video_id: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        title: String,
        resource_id: Resource,
    }
    let entries: Vec<Entry> = items(json)?;
    Ok(entries
        .into_iter()
        .map(|entry| Upload {
            video_id: entry.resource_id.video_id,
            title: entry.title,
        })
        .filter(|upload| is_video_id(&upload.video_id))
        .collect())
}

fn parse_feed(xml: &str) -> Result<Vec<Upload>> {
    let doc = roxmltree::Document::parse(xml).context("the feed is not XML")?;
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
                title: text(entry, "title")?,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload(video_id: &str, title: &str) -> Upload {
        Upload {
            video_id: video_id.into(),
            title: title.into(),
        }
    }

    #[test]
    fn reads_details() {
        let found = r#"{"items":[{"snippet":{"title":"A | xQc Reacts","channelId":"UC1"}}]}"#;
        let details: Vec<Details> = items(found).unwrap();
        assert_eq!(
            (&*details[0].title, &*details[0].channel_id),
            ("A | xQc Reacts", "UC1")
        );
        assert_eq!(items::<Details>(r#"{"items":[]}"#).unwrap(), []);
        assert_eq!(items::<Details>("{}").unwrap(), []);
        assert!(items::<Details>("<html>").is_err());
    }

    #[test]
    fn reads_uploads() {
        let json = r#"{"items":[
            {"snippet":{"title":"A & B | xQc Reacts","resourceId":{"videoId":"xeEUPV25hcI"}}},
            {"snippet":{"title":"Ignored","resourceId":{"videoId":"bad id"}}}]}"#;
        let expected = [upload("xeEUPV25hcI", "A & B | xQc Reacts")];
        assert_eq!(parse_uploads(json).unwrap(), expected);

        let xml = r#"<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns="http://www.w3.org/2005/Atom">
            <title>xQc</title>
            <entry><yt:videoId>xeEUPV25hcI</yt:videoId><title>A &amp; B | xQc Reacts</title></entry>
            <entry><yt:videoId>bad id</yt:videoId><title>Ignored</title></entry></feed>"#;
        assert_eq!(parse_feed(xml).unwrap(), expected);
    }
}
