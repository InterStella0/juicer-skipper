mod cache;
mod db;
mod guard;
mod private;
mod public;
mod rules;
mod uploads;
mod youtube;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use poem::{
    EndpointExt, Route, Server, get, handler, http::StatusCode, listener::TcpListener, web::Data,
};
use poem_openapi::OpenApiService;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::signal::unix::{SignalKind, signal};

const LEADS_EVERY: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct App {
    pub db: PgPool,
    pub cache: cache::Cache,
    /// Stops all new analysis while existing skips keep working.
    pub paused: bool,
    /// Without it, only the worker checks videos.
    pub youtube: Option<youtube::Youtube>,
    /// Makes the codes that stand for senders. See `guard::sender`.
    pub sender_key: Arc<str>,
}

fn env(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("{name} is not set"))
}

fn secret(name: &str) -> Result<String> {
    let value = env(name)?;
    ensure!(value.len() >= 32, "{name} must be at least 32 characters");
    Ok(value)
}

#[handler]
async fn health(app: Data<&App>) -> StatusCode {
    match sqlx::query("SELECT 1").execute(&app.db).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn update_leads(app: &App) -> Result<()> {
    // Before tidying deletes the events this is counted from.
    for video in db::remember_disliked(&mut *app.db.acquire().await?, None).await? {
        app.cache.forget(&video).await;
    }
    db::tidy(&app.db).await?;
    for video in db::videos_with_new_events(&app.db).await? {
        let skips = db::spans(&app.db, &video, "manual_skip").await?;
        let watched = db::spans(&app.db, &video, "watched").await?;
        db::replace_leads(&app.db, &video, &rules::leads(&skips, &watched)).await?;
        app.cache.forget(&video).await;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&env("DATABASE_URL")?)
        .await?;
    sqlx::migrate!("../../migrations").run(&db).await?;
    let youtube = env("YOUTUBE_API_KEY").ok().filter(|key| !key.is_empty());
    if youtube.is_none() {
        tracing::warn!("YOUTUBE_API_KEY is not set: videos are queued without checking them");
    }
    let admin_token = secret("ADMIN_TOKEN")?;
    let app = App {
        db,
        cache: cache::Cache::connect(&env("REDIS_URL")?).await?,
        paused: std::env::var("ANALYSIS_PAUSED").is_ok_and(|v| v == "true"),
        youtube: youtube.map(|key| youtube::Youtube {
            key,
            url: env("YOUTUBE_API_URL").unwrap_or_else(|_| youtube::Youtube::URL.to_owned()),
        }),
        // Never leaves the server, and saves another setting. A new token only makes people count anew.
        sender_key: admin_token.as_str().into(),
    };

    let background = app.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = update_leads(&background).await {
                tracing::error!("updating leads: {e:#}");
            }
            tokio::time::sleep(LEADS_EVERY).await;
        }
    });

    tokio::spawn(uploads::watch(app.clone()));

    let service = OpenApiService::new(public::Public(app.clone()), "Juicer Skipper", "1");
    let spec = service.spec_endpoint();
    let routes = Route::new()
        .at("/healthz", get(health))
        .at("/v1/openapi.json", spec)
        .nest("/internal", private::worker_routes(secret("WORKER_TOKEN")?))
        .nest("/admin", private::admin_routes(admin_token))
        .nest("/", service)
        // Requests are not logged, because the log would contain IP addresses.
        .data(app);

    let mut terminate = signal(SignalKind::terminate())?;
    Server::new(TcpListener::bind("0.0.0.0:3000"))
        .run_with_graceful_shutdown(
            routes,
            async move {
                terminate.recv().await;
            },
            Some(Duration::from_secs(10)),
        )
        .await?;
    Ok(())
}
