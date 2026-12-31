//! Keeps videos out that are not reactions on xQc's channels. The extension checks too, but
//! anyone can call the API without it.

use std::net::IpAddr;

use anyhow::Result;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use skipper_core::is_reaction;
use uuid::Uuid;

use crate::{App, db};

/// Videos one address may have looked up per hour.
const LOOKUPS: i64 = 30;
/// YouTube allows 10,000 calls a day. Looking for new uploads takes about 1,500 of them.
const LOOKUPS_BY_ALL: i64 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// Not a reaction, not one of the channels, or no such video.
    Refused,
    TooMany,
    /// YouTube cannot be asked now, so nobody can tell.
    Unknown,
}

/// Asks YouTube about a video once, and remembers the answer.
pub async fn check(app: &App, video: &str, who: &str) -> Result<Verdict> {
    let Some(youtube) = &app.youtube else {
        // The worker still checks before it downloads anything.
        return Ok(Verdict::Allowed);
    };
    if db::is_known(&app.db, video).await? {
        return Ok(Verdict::Allowed);
    }
    if app.cache.is_refused(video).await {
        return Ok(Verdict::Refused);
    }
    if !app.cache.allow("lookup", who, LOOKUPS, 3600).await {
        return Ok(Verdict::TooMany);
    }
    let day = 24 * 3600;
    if !app.cache.allow("lookup", "all", LOOKUPS_BY_ALL, day).await {
        tracing::warn!("no YouTube lookups left today");
        return Ok(Verdict::Unknown);
    }
    let details = match youtube.details(video).await {
        Ok(details) => details,
        Err(e) => {
            tracing::error!("{e:#}");
            return Ok(Verdict::Unknown);
        }
    };
    let channels = db::channels(&app.db).await?;
    let Some(details) = details.filter(|d| channels.iter().any(|c| c.id == d.channel_id)) else {
        // Not in the database, or made-up requests would fill it.
        app.cache.refuse(video).await;
        return Ok(Verdict::Refused);
    };
    let reaction = is_reaction(&details.title);
    db::remember(&app.db, video, &details, reaction).await?;
    if reaction {
        return Ok(Verdict::Allowed);
    }
    app.cache.forget(video).await;
    Ok(Verdict::Refused)
}

/// Who to count a call against. One home has a whole /64 of IPv6 addresses to pick from.
pub fn caller(ip: Option<IpAddr>) -> String {
    match ip.map(|ip| ip.to_canonical()) {
        Some(IpAddr::V6(ip)) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
        Some(ip) => ip.to_string(),
        None => "unknown".to_owned(),
    }
}

/// Stands for the caller on one video, to count people without storing addresses. Without the
/// key nobody can find the address by trying them all, or follow a caller to another video.
pub fn sender(key: &str, video: &str, caller: &str) -> Uuid {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC takes keys of any length");
    mac.update(format!("sender {video} {caller}").as_bytes());
    let code = mac.finalize().into_bytes();
    Uuid::from_slice(&code[..16]).expect("16 bytes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_home_once() {
        let caller = |ip: &str| caller(Some(ip.parse().unwrap()));
        assert_eq!(caller("203.0.113.5"), "203.0.113.5");
        assert_eq!(caller("::ffff:203.0.113.5"), "203.0.113.5");
        assert_eq!(caller("2001:db8:1:2::1"), caller("2001:db8:1:2:ffff::9"));
        assert_ne!(caller("2001:db8:1:2::1"), caller("2001:db8:1:3::1"));
    }

    #[test]
    fn a_sender_is_the_same_only_on_one_video() {
        let code = sender("key", "video1", "203.0.113.5");
        assert_eq!(code, sender("key", "video1", "203.0.113.5"));
        assert_ne!(code, sender("key", "video2", "203.0.113.5"));
        assert_ne!(code, sender("key", "video1", "203.0.113.6"));
        assert_ne!(code, sender("other", "video1", "203.0.113.5"));
    }
}
