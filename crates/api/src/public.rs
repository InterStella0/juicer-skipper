//! Endpoints used by the extension.

use poem::{error::InternalServerError, web::RealIp};
use poem_openapi::{
    ApiResponse, Enum, Object, OpenApi,
    param::Path,
    payload::{Json, PlainText},
    types::ToJSON,
};
use skipper_core::is_video_id;
use uuid::Uuid;

use crate::{
    App, db,
    guard::{self, Verdict},
    rules::{self, Timing},
};

#[derive(Object)]
struct Channel {
    id: String,
    /// Lowercase, starting with "@".
    handle: String,
    name: String,
}

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
enum Status {
    /// Never requested.
    Unknown,
    Queued,
    Running,
    /// Analysed. An empty list means there is nothing to skip.
    Ready,
    NotReaction,
    NotEligible,
    Failed,
}

#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum Action {
    Skip,
    Button,
    Marker,
}

#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum Kind {
    PausedTalk,
    TalkOver,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Segment {
    id: i64,
    start_ms: i32,
    end_ms: i32,
    kind: Kind,
    action: Action,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Segments {
    video_id: String,
    status: Status,
    /// Skip nothing if the player shows a different length.
    #[oai(skip_serializing_if_is_none)]
    duration_ms: Option<i32>,
    /// Found by viewers' browsers while the full analysis is missing.
    partial: bool,
    segments: Vec<Segment>,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Pause {
    #[oai(validator(minimum(value = "0")))]
    start_ms: i32,
    end_ms: i32,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Found {
    /// Random, and replaced by the extension every week.
    client_id: Uuid,
    /// Length of the video in this browser's player.
    #[oai(validator(minimum(value = "1")))]
    duration_ms: i32,
    #[oai(validator(min_items = 1, max_items = 100))]
    pauses: Vec<Pause>,
}

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
enum EventKind {
    ManualSkip,
    AutoSkip,
    Undo,
    Watched,
}

#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum Method {
    Keyboard,
    Scrub,
    Button,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Event {
    kind: EventKind,
    method: Option<Method>,
    #[oai(validator(minimum(value = "0")))]
    from_ms: i32,
    #[oai(validator(minimum(value = "1")))]
    to_ms: i32,
    segment_id: Option<i64>,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct Events {
    video_id: String,
    /// Random, and replaced by the extension every week.
    client_id: Uuid,
    #[oai(validator(min_items = 1, max_items = 100))]
    events: Vec<Event>,
}

#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum Problem {
    /// Skipped something worth watching.
    WrongSkip,
    /// He paused to talk and nothing happened.
    MissedPause,
    /// A skip started or ended at the wrong time. Older extensions do not say more.
    BadTiming,
    /// It skipped some of the video before he paused.
    StartsEarly,
    /// He was already talking when it skipped.
    StartsLate,
    /// He was still talking after it.
    EndsEarly,
    /// It skipped some of the video after he pressed play.
    EndsLate,
}

#[derive(Object)]
#[oai(rename_all = "camelCase")]
struct ProblemReport {
    problem: Problem,
    /// Where the viewer was.
    #[oai(validator(minimum(value = "0")))]
    at_ms: i32,
    /// Length of the video in this browser's player.
    #[oai(validator(minimum(value = "1")))]
    duration_ms: i32,
    segment_id: Option<i64>,
}

#[derive(ApiResponse)]
enum SegmentsResponse {
    /// JSON, possibly from the cache.
    #[oai(status = 200, content_type = "application/json")]
    Ok(PlainText<String>),
    #[oai(status = 400)]
    BadId,
}

#[derive(ApiResponse)]
enum Accepted {
    #[oai(status = 202)]
    Ok,
    #[oai(status = 400)]
    Invalid,
    /// No such video, or not a reaction on one of the channels.
    #[oai(status = 404)]
    UnknownVideo,
    #[oai(status = 429)]
    TooMany,
    /// Analysis is switched off, the queue is full or YouTube cannot be asked about the video.
    #[oai(status = 503)]
    Busy,
}

pub struct Public(pub App);

#[OpenApi(prefix_path = "/v1")]
impl Public {
    /// Channels the extension should act on. It checks these itself, so videos
    /// from other channels are never sent here.
    #[oai(path = "/channels", method = "get")]
    async fn channels(&self) -> poem::Result<Json<Vec<Channel>>> {
        let rows = db::channels(&self.0.db).await.map_err(fail)?;
        let channels = rows.into_iter().map(|c| Channel {
            id: c.id,
            handle: c.handle,
            name: c.name,
        });
        Ok(Json(channels.collect()))
    }

    #[oai(path = "/videos/:id/segments", method = "get")]
    async fn segments(&self, id: Path<String>) -> poem::Result<SegmentsResponse> {
        if !is_video_id(&id) {
            return Ok(SegmentsResponse::BadId);
        }
        if let Some(json) = self.0.cache.get(&id).await {
            return Ok(SegmentsResponse::Ok(PlainText(json)));
        }
        let found = self.load(&id).await.map_err(fail)?;
        let json = found.to_json_string();
        if matches!(
            found.status,
            Status::Ready | Status::NotReaction | Status::NotEligible
        ) {
            self.0.cache.put(&id, &json).await;
        }
        Ok(SegmentsResponse::Ok(PlainText(json)))
    }

    /// Asks for a video to be analysed. Safe to repeat.
    #[oai(path = "/videos/:id/request", method = "post")]
    async fn request(&self, id: Path<String>, ip: RealIp) -> poem::Result<Accepted> {
        if !is_video_id(&id) {
            return Ok(Accepted::Invalid);
        }
        if self.0.paused {
            return Ok(Accepted::Busy);
        }
        let who = guard::caller(ip.0);
        if !self.0.cache.allow("request", &who, 30, 3600).await {
            return Ok(Accepted::TooMany);
        }
        if let Some(refusal) = self.refusal(&id, &who).await? {
            return Ok(refusal);
        }
        let queued = db::request(&self.0.db, &id, 10).await.map_err(fail)?;
        Ok(if queued { Accepted::Ok } else { Accepted::Busy })
    }

    /// Pauses found by the browsers of viewers who agreed to it.
    #[oai(path = "/videos/:id/pauses", method = "post")]
    async fn pauses(
        &self,
        id: Path<String>,
        body: Json<Found>,
        ip: RealIp,
    ) -> poem::Result<Accepted> {
        let pauses: Vec<_> = body.pauses.iter().map(|p| (p.start_ms, p.end_ms)).collect();
        let valid = |&(start, end): &(i32, i32)| start < end && end <= body.duration_ms;
        if !is_video_id(&id) || !pauses.iter().all(valid) {
            return Ok(Accepted::Invalid);
        }
        let who = guard::caller(ip.0);
        if !self.0.cache.allow("pauses", &who, 120, 3600).await {
            return Ok(Accepted::TooMany);
        }
        if let Some(refusal) = self.refusal(&id, &who).await? {
            return Ok(refusal);
        }
        let sender = guard::sender(&self.0.sender_key, &id, &who);
        let (client, length) = (body.client_id, body.duration_ms);
        let published = db::add_found(&self.0.db, &id, client, sender, length, &pauses)
            .await
            .map_err(fail)?;
        if published {
            self.0.cache.forget(&id).await;
        }
        Ok(Accepted::Ok)
    }

    /// A problem a viewer pointed out with the button under the video. It changes the skip
    /// once enough people say the same.
    #[oai(path = "/videos/:id/reports", method = "post")]
    async fn report(
        &self,
        id: Path<String>,
        body: Json<ProblemReport>,
        ip: RealIp,
    ) -> poem::Result<Accepted> {
        if !is_video_id(&id) || body.at_ms > body.duration_ms {
            return Ok(Accepted::Invalid);
        }
        let who = guard::caller(ip.0);
        if !self.0.cache.allow("reports", &who, 30, 3600).await {
            return Ok(Accepted::TooMany);
        }
        if let Some(refusal) = self.refusal(&id, &who).await? {
            return Ok(refusal);
        }
        let report = db::NewReport {
            problem: match body.problem {
                Problem::WrongSkip => db::Problem::WrongSkip,
                Problem::MissedPause => db::Problem::MissedPause,
                Problem::BadTiming => db::Problem::BadTiming,
                Problem::StartsEarly => db::Problem::Timing(Timing::StartsEarly),
                Problem::StartsLate => db::Problem::Timing(Timing::StartsLate),
                Problem::EndsEarly => db::Problem::Timing(Timing::EndsEarly),
                Problem::EndsLate => db::Problem::Timing(Timing::EndsLate),
            },
            at_ms: body.at_ms,
            duration_ms: body.duration_ms,
            segment_id: body.segment_id,
            sender: guard::sender(&self.0.sender_key, &id, &who),
        };
        let changed = db::add_report(&self.0.db, &id, &report)
            .await
            .map_err(fail)?;
        if changed {
            self.0.cache.forget(&id).await;
        }
        Ok(Accepted::Ok)
    }

    /// Skips shared by viewers who agreed to it.
    #[oai(path = "/events", method = "post")]
    async fn events(&self, body: Json<Events>, ip: RealIp) -> poem::Result<Accepted> {
        let Events {
            video_id,
            client_id,
            events,
        } = body.0;
        if !is_video_id(&video_id) || events.iter().any(|e| e.to_ms <= e.from_ms) {
            return Ok(Accepted::Invalid);
        }
        let who = guard::caller(ip.0);
        if !self.0.cache.allow("events", &who, 240, 3600).await {
            return Ok(Accepted::TooMany);
        }
        let events: Vec<_> = events
            .into_iter()
            .map(|e| db::Event {
                kind: match e.kind {
                    EventKind::ManualSkip => "manual_skip",
                    EventKind::AutoSkip => "auto_skip",
                    EventKind::Undo => "undo",
                    EventKind::Watched => "watched",
                },
                method: e.method.map(|m| match m {
                    Method::Keyboard => "keyboard",
                    Method::Scrub => "scrub",
                    Method::Button => "button",
                }),
                from_ms: e.from_ms,
                to_ms: e.to_ms,
                segment_id: e.segment_id,
            })
            .collect();
        let sender = guard::sender(&self.0.sender_key, &video_id, &who);
        let known = db::add_events(&self.0.db, &video_id, client_id, sender, &events)
            .await
            .map_err(fail)?;
        Ok(if known {
            Accepted::Ok
        } else {
            Accepted::UnknownVideo
        })
    }
}

impl Public {
    /// What to answer if the video is not one to work on.
    async fn refusal(&self, id: &str, who: &str) -> poem::Result<Option<Accepted>> {
        let verdict = guard::check(&self.0, id, who).await.map_err(fail)?;
        Ok(match verdict {
            Verdict::Allowed => None,
            Verdict::Refused => Some(Accepted::UnknownVideo),
            Verdict::TooMany => Some(Accepted::TooMany),
            Verdict::Unknown => Some(Accepted::Busy),
        })
    }

    async fn load(&self, id: &str) -> anyhow::Result<Segments> {
        let mut out = Segments {
            video_id: id.to_owned(),
            status: Status::Unknown,
            duration_ms: None,
            partial: false,
            segments: Vec::new(),
        };
        let Some(video) = db::video_status(&self.0.db, id).await? else {
            return Ok(out);
        };
        out.status = match video.status.as_str() {
            "queued" => Status::Queued,
            "running" => Status::Running,
            "done" => Status::Ready,
            "not_reaction" => Status::NotReaction,
            "not_eligible" => Status::NotEligible,
            _ => Status::Failed,
        };
        if out.status == Status::Ready {
            out.duration_ms = video.duration_ms;
            out.partial = video.partial;
            let rows = db::segments(&self.0.db, video.analysis_id).await?;
            out.segments = rows.into_iter().filter_map(publish).collect();
        }
        Ok(out)
    }
}

fn publish(row: db::SegmentRow) -> Option<Segment> {
    let paused = row.kind == "paused_talk";
    let votes = rules::Votes {
        skipped: row.skipped,
        undone: row.undone,
        lead: row.lead,
        disliked: row.disliked,
    };
    let action = match rules::action(paused, row.confidence, &row.review, votes)? {
        rules::Action::Skip => Action::Skip,
        rules::Action::Button => Action::Button,
        rules::Action::Marker => Action::Marker,
    };
    Some(Segment {
        id: row.id,
        start_ms: row.start_ms,
        end_ms: row.end_ms,
        kind: if paused {
            Kind::PausedTalk
        } else {
            Kind::TalkOver
        },
        action,
    })
}

/// Logs the cause and answers with a plain 500.
pub fn fail(e: anyhow::Error) -> poem::Error {
    tracing::error!("{e:#}");
    InternalServerError(std::io::Error::other("internal error"))
}
