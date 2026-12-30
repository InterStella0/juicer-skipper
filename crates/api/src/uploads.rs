//! Queues new uploads, so that most videos are analysed before anyone opens them.

use std::time::Duration;

use anyhow::Result;

use crate::{
    App, db,
    youtube::{self, Upload},
};

const EVERY: Duration = Duration::from_secs(15 * 60);

pub async fn watch(app: App) {
    // The worker would not be given any jobs.
    if app.paused {
        return;
    }
    loop {
        if let Err(e) = check(&app).await {
            tracing::error!("looking for new uploads: {e:#}");
        }
        tokio::time::sleep(EVERY).await;
    }
}

async fn check(app: &App) -> Result<()> {
    for channel in db::channels(&app.db).await? {
        match latest(app, &channel.id).await {
            Ok(uploads) => db::add_uploads(&app.db, &uploads).await?,
            // Still listed the next time, unless the channel uploads a lot.
            Err(e) => tracing::warn!("uploads of {}: {e:#}", channel.handle),
        }
    }
    Ok(())
}

/// From YouTube's API, or from the public feed, which needs no key but often fails.
async fn latest(app: &App, channel: &str) -> Result<Vec<Upload>> {
    if let Some(youtube) = &app.youtube {
        match youtube.uploads(channel).await {
            Ok(uploads) => return Ok(uploads),
            Err(e) => tracing::warn!("uploads of {channel}, trying the feed: {e:#}"),
        }
    }
    youtube::feed(channel).await
}
