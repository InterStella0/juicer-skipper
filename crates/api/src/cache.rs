//! Redis holds only copies and counters. Every failure falls back to Postgres.

use redis::{AsyncCommands, aio::ConnectionManager};

const TTL_SECONDS: u64 = 300;

#[derive(Clone)]
pub struct Cache(ConnectionManager);

fn key(video: &str) -> String {
    format!("segments:1:{video}")
}

impl Cache {
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        Ok(Self(
            ConnectionManager::new(redis::Client::open(url)?).await?,
        ))
    }

    pub async fn get(&self, video: &str) -> Option<String> {
        let found: redis::RedisResult<Option<String>> = self.0.clone().get(key(video)).await;
        found
            .inspect_err(|e| tracing::warn!("cache read: {e}"))
            .ok()
            .flatten()
    }

    pub async fn put(&self, video: &str, json: &str) {
        let done: redis::RedisResult<()> =
            self.0.clone().set_ex(key(video), json, TTL_SECONDS).await;
        if let Err(e) = done {
            tracing::warn!("cache write: {e}");
        }
    }

    pub async fn forget(&self, video: &str) {
        let done: redis::RedisResult<()> = self.0.clone().del(key(video)).await;
        if let Err(e) = done {
            tracing::warn!("cache delete: {e}");
        }
    }

    /// Counts a call and returns whether it is within `limit` per `seconds`.
    pub async fn allow(&self, what: &str, who: &str, limit: i64, seconds: i64) -> bool {
        let key = format!("limit:{what}:{who}");
        let count: redis::RedisResult<(i64,)> = redis::pipe()
            .atomic()
            .incr(&key, 1)
            .cmd("EXPIRE")
            .arg(&key)
            .arg(seconds)
            .arg("NX")
            .ignore()
            .query_async(&mut self.0.clone())
            .await;
        match count {
            Ok((n,)) => n <= limit,
            Err(e) => {
                tracing::warn!("rate limit: {e}");
                true
            }
        }
    }
}
