//! All SQL lives here.

use anyhow::Result;
use skipper_core::{Job, Outcome, Report, Segment, is_reaction};
use sqlx::{FromRow, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    rules::{self, Lead, Span, Times, Timing},
    youtube::{Details, Upload},
};

const MAX_ATTEMPTS: i32 = 3;
/// Open jobs allowed before new requests are refused.
const MAX_QUEUE: i64 = 500;
/// Events kept per person per video.
const MAX_EVENTS: i64 = 500;
/// Reports kept per video, and of those per person, so nobody can use up the room.
const MAX_REPORTS: i64 = 200;
const MAX_REPORTS_EACH: i64 = 20;
/// Second looks per video. Each downloads it again.
const MAX_LOOKS: i64 = 5;
/// Pauses kept per person per video.
const MAX_FOUND: i64 = 200;
/// Enough to offer a button but not to skip: a browser sees that the picture is
/// frozen, not who is talking.
const FOUND_CONFIDENCE: f64 = 0.6;

#[derive(FromRow)]
pub struct Channel {
    pub id: String,
    pub handle: String,
    pub name: String,
}

pub async fn channels(db: &PgPool) -> Result<Vec<Channel>> {
    Ok(
        sqlx::query_as("SELECT id, handle, name FROM channels WHERE enabled ORDER BY id")
            .fetch_all(db)
            .await?,
    )
}

#[derive(FromRow)]
pub struct VideoStatus {
    pub status: String,
    pub duration_ms: Option<i32>,
    pub analysis_id: i64,
    /// Found by viewers' browsers, so parts of the video may be missing.
    pub partial: bool,
}

/// The published analysis if there is one, otherwise the most recent attempt.
pub async fn video_status(db: &PgPool, video: &str) -> Result<Option<VideoStatus>> {
    Ok(sqlx::query_as(
        "SELECT a.status, v.duration_ms, a.id AS analysis_id, a.source = 'viewers' AS partial
         FROM videos v JOIN analyses a ON a.video_id = v.id
         WHERE v.id = $1
         ORDER BY (a.id = v.active_analysis_id) IS TRUE DESC, a.id DESC LIMIT 1",
    )
    .bind(video)
    .fetch_optional(db)
    .await?)
}

#[derive(FromRow)]
pub struct SegmentRow {
    pub id: i64,
    pub start_ms: i32,
    pub end_ms: i32,
    pub kind: String,
    pub confidence: f64,
    pub review: String,
    pub skipped: i64,
    pub undone: i64,
    pub lead: bool,
    pub disliked: bool,
}

pub async fn segments(db: &PgPool, analysis: i64) -> Result<Vec<SegmentRow>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.start_ms, s.end_ms, s.kind, s.confidence, s.review, s.disliked,
             count(DISTINCT e.sender) FILTER (WHERE e.kind = 'auto_skip') AS skipped,
             count(DISTINCT e.sender) FILTER (WHERE e.kind = 'undo' AND EXISTS (
                 SELECT FROM viewer_events auto WHERE auto.segment_id = e.segment_id
                     AND auto.sender = e.sender AND auto.kind = 'auto_skip')) AS undone,
             EXISTS (SELECT FROM leads l WHERE l.video_id = a.video_id
                 AND l.start_ms < s.end_ms AND l.end_ms > s.start_ms) AS lead
         FROM segments s
         JOIN analyses a ON a.id = s.analysis_id
         LEFT JOIN viewer_events e ON e.segment_id = s.id
         WHERE s.analysis_id = $1
         GROUP BY s.id, a.video_id ORDER BY s.start_ms",
    )
    .bind(analysis)
    .fetch_all(db)
    .await?)
}

/// Whether the title and channel were checked already, or the worker is about to.
pub async fn is_known(db: &PgPool, video: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM videos v WHERE v.id = $1 AND (v.title IS NOT NULL
             OR EXISTS (SELECT FROM analyses a
                 WHERE a.video_id = v.id AND a.status IN ('queued', 'running'))))",
    )
    .bind(video)
    .fetch_one(db)
    .await?)
}

/// Saves what YouTube says about a video. One that is not a reaction is settled with that.
pub async fn remember(db: &PgPool, video: &str, details: &Details, reaction: bool) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO videos (id, title, channel_id) VALUES ($1, $2, $3)
         ON CONFLICT (id) DO UPDATE SET title = $2, channel_id = $3",
    )
    .bind(video)
    .bind(&details.title)
    .bind(&details.channel_id)
    .execute(&mut *tx)
    .await?;
    if !reaction {
        sqlx::query(
            "WITH a AS (
                 INSERT INTO analyses (video_id, status, finished_at)
                 VALUES ($1, 'not_reaction', now()) RETURNING id)
             UPDATE videos SET active_analysis_id = a.id FROM a WHERE videos.id = $1",
        )
        .bind(video)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Queues a video unless the worker already analysed it or failed in the last day. One that
/// is already queued moves up if this request matters more.
/// Returns false when the queue is full.
pub async fn request(db: &PgPool, video: &str, priority: i32) -> Result<bool> {
    let open: i64 =
        sqlx::query_scalar("SELECT count(*) FROM analyses WHERE status IN ('queued', 'running')")
            .fetch_one(db)
            .await?;
    if open >= MAX_QUEUE {
        return Ok(false);
    }
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO videos (id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO analyses (video_id, priority)
         SELECT v.id, $2 FROM videos v
         WHERE v.id = $1 AND NOT EXISTS (
             SELECT FROM analyses a WHERE a.id = v.active_analysis_id AND a.source = 'worker')
         AND NOT EXISTS (
             SELECT FROM analyses a WHERE a.video_id = v.id
                 AND a.status = 'failed' AND a.finished_at > now() - interval '1 day')
         ON CONFLICT (video_id) WHERE status IN ('queued', 'running')
             DO UPDATE SET priority = greatest(analyses.priority, excluded.priority)",
    )
    .bind(video)
    .bind(priority)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Queues a fresh analysis; the current one stays published until it finishes.
pub async fn reanalyse(db: &PgPool, video: &str) -> Result<bool> {
    let done = sqlx::query(
        "INSERT INTO analyses (video_id, priority) SELECT id, 5 FROM videos WHERE id = $1
         ON CONFLICT DO NOTHING",
    )
    .bind(video)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn add_uploads(db: &PgPool, uploads: &[Upload]) -> Result<()> {
    for upload in uploads.iter().filter(|u| is_reaction(&u.title)) {
        request(db, &upload.video_id, 0).await?;
    }
    Ok(())
}

pub async fn lease(db: &PgPool) -> Result<Option<Job>> {
    let token = Uuid::new_v4().to_string();
    let row: Option<(i64, String, Option<i32>)> = sqlx::query_as(
        "UPDATE analyses SET status = 'running', attempts = attempts + 1, lease_token = $1,
             lease_until = now() + interval '5 minutes'
         WHERE id = (
             SELECT id FROM analyses
             WHERE (status = 'queued' AND available_at <= now())
                OR (status = 'running' AND lease_until < now() AND attempts < $2)
             ORDER BY priority DESC, id LIMIT 1 FOR UPDATE SKIP LOCKED)
         RETURNING id, video_id, look_ms",
    )
    .bind(&token)
    .bind(MAX_ATTEMPTS)
    .fetch_optional(db)
    .await?;
    let Some((analysis_id, video_id, look_ms)) = row else {
        return Ok(None);
    };
    let channels = channels(db).await?.into_iter().map(|c| c.id).collect();
    Ok(Some(Job {
        analysis_id,
        lease_token: token,
        video_id,
        channels,
        look_ms,
    }))
}

pub async fn heartbeat(db: &PgPool, analysis: i64, token: &str) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE analyses SET lease_until = now() + interval '5 minutes'
         WHERE id = $1 AND lease_token = $2 AND status = 'running'",
    )
    .bind(analysis)
    .bind(token)
    .execute(db)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Stores a report and publishes it. Returns the video, or `None` if the lease was lost.
pub async fn finish(
    db: &PgPool,
    analysis: i64,
    token: &str,
    report: &Report,
) -> Result<Option<String>> {
    let mut tx = db.begin().await?;
    let held: Option<(String, i32, Option<i32>)> = sqlx::query_as(
        "SELECT video_id, attempts, look_ms FROM analyses
         WHERE id = $1 AND lease_token = $2 AND status = 'running' FOR UPDATE",
    )
    .bind(analysis)
    .bind(token)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((video, attempts, look)) = held else {
        return Ok(None);
    };

    if look.is_some() {
        if let (Outcome::Done { segments }, Some(info)) = (&report.outcome, &report.video) {
            add_looked(&mut tx, &video, info.duration_ms, segments).await?;
        }
    } else if let Some(info) = &report.video {
        sqlx::query(
            "UPDATE videos SET title = $2, channel_id = $3, duration_ms = $4 WHERE id = $1",
        )
        .bind(&video)
        .bind(&info.title)
        .bind(&info.channel_id)
        .bind(info.duration_ms)
        .execute(&mut *tx)
        .await?;
    }
    let (status, error, segments): (_, Option<&str>, &[Segment]) = match &report.outcome {
        Outcome::Done { segments } => ("done", None, segments),
        Outcome::NotReaction => ("not_reaction", None, &[]),
        Outcome::NotEligible => ("not_eligible", None, &[]),
        Outcome::Blocked => ("queued", Some("YouTube refused the worker"), &[]),
        Outcome::Failed { error } if attempts < MAX_ATTEMPTS => ("queued", Some(error), &[]),
        Outcome::Failed { error } => ("failed", Some(error), &[]),
    };
    for s in segments.iter().filter(|_| look.is_none()) {
        sqlx::query(
            "INSERT INTO segments (analysis_id, start_ms, end_ms, kind, confidence, signals)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(analysis)
        .bind(s.start_ms)
        .bind(s.end_ms)
        .bind(s.kind.as_str())
        .bind(s.confidence)
        .bind(Json(s.signals))
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE analyses SET status = $2, error = $3, detector_version = $4, lease_token = NULL,
             lease_until = NULL, available_at = now() + attempts * interval '5 minutes',
             finished_at = CASE WHEN $2 = 'queued' THEN NULL ELSE now() END
         WHERE id = $1",
    )
    .bind(analysis)
    .bind(status)
    .bind(error)
    .bind(report.detector_version)
    .execute(&mut *tx)
    .await?;
    if report.outcome == Outcome::Blocked {
        // Not the video's fault, so it keeps its attempts.
        sqlx::query("UPDATE analyses SET attempts = attempts - 1 WHERE id = $1")
            .bind(analysis)
            .execute(&mut *tx)
            .await?;
    }
    if look.is_none() && !matches!(report.outcome, Outcome::Failed { .. } | Outcome::Blocked) {
        sqlx::query("UPDATE videos SET active_analysis_id = $2 WHERE id = $1")
            .bind(&video)
            .bind(analysis)
            .execute(&mut *tx)
            .await?;
    }
    // Reports from before the video was analysed, or while the worker was looking.
    act_on_missed(&mut tx, &video).await?;
    tx.commit().await?;
    Ok(Some(video))
}

pub struct Event {
    pub kind: &'static str,
    pub method: Option<&'static str>,
    pub from_ms: i32,
    pub to_ms: i32,
    pub segment_id: Option<i64>,
}

/// Stores events for an analysed video. Returns false if there is no such video.
pub async fn add_events(
    db: &PgPool,
    video: &str,
    client: Uuid,
    sender: Uuid,
    events: &[Event],
) -> Result<bool> {
    let mut tx = db.begin().await?;
    let known: Option<(i64, i32)> = sqlx::query_as(
        "SELECT a.id, v.duration_ms FROM videos v JOIN analyses a ON a.id = v.active_analysis_id
         WHERE v.id = $1 AND a.status = 'done' AND v.duration_ms IS NOT NULL",
    )
    .bind(video)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((analysis, duration)) = known else {
        return Ok(false);
    };
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM viewer_events WHERE video_id = $1 AND sender = $2",
    )
    .bind(video)
    .bind(sender)
    .fetch_one(&mut *tx)
    .await?;
    let room = (MAX_EVENTS - stored).max(0) as usize;
    for e in events
        .iter()
        .filter(|e| e.to_ms <= duration + 2_000)
        .take(room)
    {
        sqlx::query(
            "INSERT INTO viewer_events
                 (video_id, client_id, kind, method, from_ms, to_ms, segment_id, sender)
             VALUES ($1, $2, $3, $4, $5, $6,
                 (SELECT id FROM segments WHERE id = $7 AND analysis_id = $8), $9)",
        )
        .bind(video)
        .bind(client)
        .bind(e.kind)
        .bind(e.method)
        .bind(e.from_ms)
        .bind(e.to_ms)
        .bind(e.segment_id)
        .bind(analysis)
        .bind(sender)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Stores pauses one browser found, and publishes those another browser found too.
/// Does nothing once the worker has analysed the video. Returns whether any were published.
pub async fn add_found(
    db: &PgPool,
    video: &str,
    client: Uuid,
    sender: Uuid,
    duration_ms: i32,
    pauses: &[(i32, i32)],
) -> Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO videos (id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    // Locked, so two reports at once cannot publish the same pause twice.
    sqlx::query("SELECT FROM videos WHERE id = $1 FOR UPDATE")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    let active: Option<(i64, String)> = sqlx::query_as(
        "SELECT a.id, a.source FROM videos v JOIN analyses a ON a.id = v.active_analysis_id
         WHERE v.id = $1",
    )
    .bind(video)
    .fetch_optional(&mut *tx)
    .await?;
    if active
        .as_ref()
        .is_some_and(|(_, source)| source == "worker")
    {
        return Ok(false);
    }
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM found_pauses WHERE video_id = $1 AND sender = $2")
            .bind(video)
            .bind(sender)
            .fetch_one(&mut *tx)
            .await?;
    for (start, end) in pauses.iter().take((MAX_FOUND - stored).max(0) as usize) {
        sqlx::query(
            "INSERT INTO found_pauses (video_id, client_id, duration_ms, start_ms, end_ms, sender)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(video)
        .bind(client)
        .bind(duration_ms)
        .bind(start)
        .bind(end)
        .bind(sender)
        .execute(&mut *tx)
        .await?;
    }

    let found: Vec<(Uuid, Uuid, i32, i32)> = sqlx::query_as(
        "SELECT client_id, sender, start_ms, end_ms FROM found_pauses
         WHERE video_id = $1 AND abs(duration_ms - $2) <= $3 ORDER BY start_ms, id",
    )
    .bind(video)
    .bind(duration_ms)
    .bind(rules::SAME_MS)
    .fetch_all(&mut *tx)
    .await?;
    let found: Vec<_> = found
        .into_iter()
        .map(|(client, sender, from_ms, to_ms)| Span {
            client,
            sender,
            from_ms,
            to_ms,
        })
        .collect();
    let active = active.map(|(id, _)| id);
    let taken: Vec<(i32, i32)> =
        sqlx::query_as("SELECT start_ms, end_ms FROM segments WHERE analysis_id = $1")
            .bind(active)
            .fetch_all(&mut *tx)
            .await?;
    let agreed = rules::agreed(&found, &taken);
    if !agreed.is_empty() {
        let analysis = match active {
            Some(id) => id,
            None => {
                sqlx::query_scalar(
                    "WITH a AS (
                         INSERT INTO analyses (video_id, status, source, finished_at)
                         VALUES ($1, 'done', 'viewers', now()) RETURNING id)
                     UPDATE videos SET active_analysis_id = a.id, duration_ms = $2 FROM a
                     WHERE videos.id = $1 RETURNING a.id",
                )
                .bind(video)
                .bind(duration_ms)
                .fetch_one(&mut *tx)
                .await?
            }
        };
        for (start, end) in &agreed {
            sqlx::query(
                "INSERT INTO segments (analysis_id, start_ms, end_ms, kind, confidence, signals)
                 VALUES ($1, $2, $3, 'paused_talk', $4, '{\"picture\": 1}')",
            )
            .bind(analysis)
            .bind(start)
            .bind(end)
            .bind(FOUND_CONFIDENCE)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(!agreed.is_empty())
}

/// Videos whose events changed recently, so their leads need recalculating.
pub async fn videos_with_new_events(db: &PgPool) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT video_id FROM viewer_events WHERE created_at > now() - interval '30 minutes'",
    )
    .fetch_all(db)
    .await?)
}

pub async fn spans(db: &PgPool, video: &str, kind: &str) -> Result<Vec<Span>> {
    let rows: Vec<(Uuid, Uuid, i32, i32)> = sqlx::query_as(
        "SELECT client_id, sender, from_ms, to_ms FROM viewer_events WHERE video_id = $1 AND kind = $2",
    )
    .bind(video)
    .bind(kind)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(client, sender, from_ms, to_ms)| Span {
            client,
            sender,
            from_ms,
            to_ms,
        })
        .collect())
}

pub async fn replace_leads(db: &PgPool, video: &str, leads: &[Lead]) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM leads WHERE video_id = $1")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    for lead in leads {
        sqlx::query(
            "INSERT INTO leads (video_id, start_ms, end_ms, skippers, viewers)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(video)
        .bind(lead.start_ms)
        .bind(lead.end_ms)
        .bind(lead.skippers)
        .bind(lead.viewers)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[derive(FromRow)]
pub struct MissedSpot {
    pub video_id: String,
    pub title: Option<String>,
    pub start_ms: i32,
    pub end_ms: i32,
    pub skippers: i32,
    pub viewers: i32,
}

/// Leads that no paused-talk segment covers: likely misses to look at.
pub async fn missed_spots(db: &PgPool) -> Result<Vec<MissedSpot>> {
    Ok(sqlx::query_as(
        "SELECT l.video_id, v.title, l.start_ms, l.end_ms, l.skippers, l.viewers
         FROM leads l JOIN videos v ON v.id = l.video_id
         WHERE NOT EXISTS (SELECT FROM segments s WHERE s.analysis_id = v.active_analysis_id
             AND s.kind = 'paused_talk' AND s.start_ms < l.end_ms AND s.end_ms > l.start_ms)
         ORDER BY l.skippers DESC LIMIT 200",
    )
    .fetch_all(db)
    .await?)
}

/// What a viewer says is wrong, and the segment it is about.
#[derive(Debug, Clone, Copy)]
pub enum Problem {
    WrongSkip,
    MissedPause,
    /// From extensions that do not ask which end is wrong.
    BadTiming,
    Timing(Timing),
}

pub struct NewReport {
    pub problem: Problem,
    pub at_ms: i32,
    pub duration_ms: i32,
    pub segment_id: Option<i64>,
    pub sender: Uuid,
}

/// Stores a report and does what enough people ask for. Returns whether a skip changed.
pub async fn add_report(db: &PgPool, video: &str, report: &NewReport) -> Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO videos (id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    // Locked, so two reports at once cannot both be the third.
    sqlx::query("SELECT FROM videos WHERE id = $1 FOR UPDATE")
        .bind(video)
        .execute(&mut *tx)
        .await?;
    let problem = match report.problem {
        Problem::WrongSkip => "wrong_skip",
        Problem::MissedPause => "missed_pause",
        Problem::BadTiming => "bad_timing",
        Problem::Timing(timing) => timing.as_str(),
    };
    // For a missed pause the server works out which segment it is.
    let segment = match report.problem {
        Problem::MissedPause => None,
        _ => report.segment_id,
    };
    let stored: Option<Option<i64>> = sqlx::query_scalar(
        "INSERT INTO reports (video_id, problem, at_ms, duration_ms, segment_id, sender)
         SELECT $1, $2, $3, $4,
             (SELECT s.id FROM segments s JOIN analyses a ON a.id = s.analysis_id
                 WHERE s.id = $5 AND a.video_id = $1), $6
         WHERE (SELECT count(*) FROM reports WHERE video_id = $1) < $7
             AND (SELECT count(*) FROM reports WHERE video_id = $1 AND sender = $6) < $8
         RETURNING segment_id",
    )
    .bind(video)
    .bind(problem)
    .bind(report.at_ms)
    .bind(report.duration_ms)
    .bind(segment)
    .bind(report.sender)
    .bind(MAX_REPORTS)
    .bind(MAX_REPORTS_EACH)
    .fetch_optional(&mut *tx)
    .await?;
    let changed = match (report.problem, stored) {
        (_, None) => false,
        (Problem::MissedPause, _) => act_on_missed(&mut tx, video).await?,
        (_, Some(None)) => false,
        (Problem::WrongSkip | Problem::BadTiming, Some(Some(segment))) => {
            !remember_disliked(&mut tx, Some(segment)).await?.is_empty()
        }
        (Problem::Timing(timing), Some(Some(segment))) => {
            fix_timing(&mut tx, segment, timing).await?
        }
    };
    tx.commit().await?;
    Ok(changed)
}

/// Moves the start or end of a segment a little once enough people say it is wrong. Those
/// reports are then used up, so it moves again only if people still complain.
async fn fix_timing(tx: &mut PgConnection, segment: i64, timing: Timing) -> Result<bool> {
    let count = "SELECT count(DISTINCT sender) FROM reports
         WHERE segment_id = $1 AND problem = $2 AND NOT used";
    let mut people = [0i64; 2];
    for (people, problem) in people.iter_mut().zip([timing, timing.opposite()]) {
        *people = sqlx::query_scalar(count)
            .bind(segment)
            .bind(problem.as_str())
            .fetch_one(&mut *tx)
            .await?;
    }
    let [asking, against] = people;
    if asking < rules::MIN_PEOPLE || asking <= against {
        return Ok(false);
    }
    sqlx::query("UPDATE reports SET used = true WHERE segment_id = $1 AND problem IN ($2, $3)")
        .bind(segment)
        .bind(timing.as_str())
        .bind(timing.opposite().as_str())
        .execute(&mut *tx)
        .await?;
    let (start_ms, end_ms, start_moved_ms, end_moved_ms, duration): (i32, i32, i32, i32, i32) =
        sqlx::query_as(
            "SELECT s.start_ms, s.end_ms, s.start_moved_ms, s.end_moved_ms,
                 coalesce(v.duration_ms, s.end_ms)
             FROM segments s JOIN analyses a ON a.id = s.analysis_id
             JOIN videos v ON v.id = a.video_id WHERE s.id = $1",
        )
        .bind(segment)
        .fetch_one(&mut *tx)
        .await?;
    let times = Times {
        start_ms,
        end_ms,
        start_moved_ms,
        end_moved_ms,
    };
    let Some(better) = timing.fix(times, duration) else {
        return Ok(false);
    };
    sqlx::query(
        "UPDATE segments SET start_ms = $2, end_ms = $3, start_moved_ms = $4, end_moved_ms = $5
         WHERE id = $1",
    )
    .bind(segment)
    .bind(better.start_ms)
    .bind(better.end_ms)
    .bind(better.start_moved_ms)
    .bind(better.end_moved_ms)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Offers a button for pauses that enough people missed: at a segment we were not sure about or
/// took for talking over the video, or else after the worker looked there again.
/// Returns whether a skip changed.
async fn act_on_missed(tx: &mut PgConnection, video: &str) -> Result<bool> {
    let active: Option<(i64, i32)> = sqlx::query_as(
        "SELECT a.id, v.duration_ms FROM videos v JOIN analyses a ON a.id = v.active_analysis_id
         WHERE v.id = $1 AND a.status = 'done' AND a.source = 'worker'
             AND v.duration_ms IS NOT NULL",
    )
    .bind(video)
    .fetch_optional(&mut *tx)
    .await?;
    // The full analysis comes first, and looks at these reports when it is done.
    let Some((analysis, duration)) = active else {
        return Ok(false);
    };
    let segments: Vec<(i64, i32, i32)> =
        sqlx::query_as("SELECT id, start_ms, end_ms FROM segments WHERE analysis_id = $1")
            .bind(analysis)
            .fetch_all(&mut *tx)
            .await?;
    // Another length is another edit of the video, where the times mean something else.
    let open: Vec<(i64, i32, Uuid)> = sqlx::query_as(
        "SELECT id, at_ms, sender FROM reports
         WHERE video_id = $1 AND problem = 'missed_pause' AND segment_id IS NULL AND NOT used
             AND sender IS NOT NULL AND abs(duration_ms - $2) <= $3 ORDER BY at_ms",
    )
    .bind(video)
    .bind(duration)
    .bind(rules::SAME_LENGTH_MS)
    .fetch_all(&mut *tx)
    .await?;
    let mut unexplained = Vec::new();
    for (report, at_ms, sender) in open {
        let Some(segment) = rules::meant(at_ms, &segments) else {
            unexplained.push((report, at_ms, sender));
            continue;
        };
        sqlx::query("UPDATE reports SET segment_id = $2 WHERE id = $1")
            .bind(report)
            .bind(segment)
            .execute(&mut *tx)
            .await?;
    }
    let changed = sqlx::query(
        "UPDATE segments s SET kind = 'paused_talk', confidence = $2
         WHERE s.analysis_id = $1 AND s.review <> 'rejected'
             AND (s.kind = 'talk_over' OR s.confidence < $3)
             AND (SELECT count(DISTINCT r.sender) FROM reports r
                 WHERE r.segment_id = s.id AND r.problem = 'missed_pause') >= $4",
    )
    .bind(analysis)
    .bind(FOUND_CONFIDENCE)
    .bind(rules::OFFER)
    .bind(rules::MIN_PEOPLE)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;

    if let Some((look_ms, reports)) = rules::place(&unexplained) {
        // Not twice at the same place, and not while another job for the video is open.
        let queued = sqlx::query(
            "INSERT INTO analyses (video_id, priority, look_ms) SELECT $1, 5, $2
             WHERE (SELECT count(*) FROM analyses WHERE video_id = $1 AND look_ms IS NOT NULL) < $3
                 AND NOT EXISTS (SELECT FROM analyses WHERE video_id = $1
                     AND abs(look_ms - $2) <= $4)
             ON CONFLICT DO NOTHING",
        )
        .bind(video)
        .bind(look_ms)
        .bind(MAX_LOOKS)
        .bind(rules::SAME_REPORT_MS)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if queued {
            sqlx::query("UPDATE reports SET used = true WHERE id = ANY($1)")
                .bind(&reports)
                .execute(&mut *tx)
                .await?;
        }
    }
    Ok(changed)
}

/// Adds what the worker found on a second look, as buttons.
async fn add_looked(
    tx: &mut PgConnection,
    video: &str,
    duration_ms: i32,
    segments: &[Segment],
) -> Result<()> {
    for s in segments {
        sqlx::query(
            "INSERT INTO segments (analysis_id, start_ms, end_ms, kind, confidence, signals)
             SELECT v.active_analysis_id, $2, $3, 'paused_talk', $4, $5 FROM videos v
             WHERE v.id = $1 AND abs(v.duration_ms - $6) <= $7
                 AND v.active_analysis_id IS NOT NULL
                 AND NOT EXISTS (SELECT FROM segments s WHERE s.analysis_id = v.active_analysis_id
                     AND s.start_ms < $3 AND s.end_ms > $2)",
        )
        .bind(video)
        .bind(s.start_ms)
        .bind(s.end_ms)
        .bind(FOUND_CONFIDENCE)
        .bind(Json(s.signals))
        .bind(duration_ms)
        .bind(rules::SAME_LENGTH_MS)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

#[derive(FromRow)]
pub struct ReportRow {
    pub video_id: String,
    pub title: Option<String>,
    pub problem: String,
    pub at_ms: i32,
    pub segment_id: Option<i64>,
    pub start_ms: Option<i32>,
    pub end_ms: Option<i32>,
    pub review: Option<String>,
    pub sent: String,
}

/// The newest reports first, with the segment each is about.
pub async fn reports(db: &PgPool) -> Result<Vec<ReportRow>> {
    Ok(sqlx::query_as(
        "SELECT r.video_id, v.title, r.problem, r.at_ms, r.segment_id, s.start_ms, s.end_ms,
             s.review, to_char(r.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS sent
         FROM reports r JOIN videos v ON v.id = r.video_id
         LEFT JOIN segments s ON s.id = r.segment_id
         ORDER BY r.id DESC LIMIT 200",
    )
    .fetch_all(db)
    .await?)
}

/// Returns the segment's video.
pub async fn review(db: &PgPool, segment: i64, review: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "UPDATE segments s SET review = $2 FROM analyses a
         WHERE s.id = $1 AND a.id = s.analysis_id RETURNING a.video_id",
    )
    .bind(segment)
    .bind(review)
    .fetch_optional(db)
    .await?)
}

/// Marks segments that enough viewers undid or reported, and returns their videos.
/// Looks at all of them unless given one.
pub async fn remember_disliked(db: &mut PgConnection, segment: Option<i64>) -> Result<Vec<String>> {
    let counted: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT segment_id, count(*) AS skipped, count(*) FILTER (WHERE against) AS against
         FROM (SELECT e.segment_id, bool_or(e.kind <> 'auto_skip') AS against
             FROM (SELECT segment_id, sender, kind FROM viewer_events
                     WHERE kind IN ('auto_skip', 'undo')
                 UNION ALL SELECT segment_id, sender, 'report' FROM reports
                     WHERE problem IN ('wrong_skip', 'bad_timing') AND sender IS NOT NULL) e
             JOIN segments s ON s.id = e.segment_id
             WHERE NOT s.disliked AND ($1::bigint IS NULL OR s.id = $1)
             GROUP BY e.segment_id, e.sender
             HAVING bool_or(e.kind <> 'undo')) people
         GROUP BY segment_id",
    )
    .bind(segment)
    .fetch_all(&mut *db)
    .await?;
    let disliked: Vec<i64> = counted
        .into_iter()
        .filter(|&(_, skipped, against)| rules::disliked(skipped, against))
        .map(|(id, ..)| id)
        .collect();
    Ok(sqlx::query_scalar(
        "UPDATE segments s SET disliked = true FROM analyses a
         WHERE s.id = ANY($1) AND a.id = s.analysis_id RETURNING a.video_id",
    )
    .bind(&disliked)
    .fetch_all(&mut *db)
    .await?)
}

/// Gives up on jobs whose worker vanished too often, and deletes what viewers sent long ago.
pub async fn tidy(db: &PgPool) -> Result<()> {
    sqlx::query(
        "UPDATE analyses SET status = 'failed', error = 'worker stopped responding',
             finished_at = now()
         WHERE status = 'running' AND lease_until < now() AND attempts >= $1",
    )
    .bind(MAX_ATTEMPTS)
    .execute(db)
    .await?;
    for table in ["viewer_events", "found_pauses", "reports"] {
        let old = format!("DELETE FROM {table} WHERE created_at < now() - interval '90 days'");
        sqlx::query(sqlx::AssertSqlSafe(old)).execute(db).await?;
    }
    Ok(())
}
