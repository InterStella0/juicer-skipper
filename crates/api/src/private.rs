//! Endpoints for the worker and for reviewing results. Each needs its own token.

use poem::{
    Endpoint, EndpointExt, IntoResponse, Request, Response, Result, Route, handler,
    http::StatusCode,
    post,
    web::{Data, Json, Path},
};
use serde::{Deserialize, Serialize};
use skipper_core::{LeasedReport, Upload};

use crate::{App, db, public::fail};

pub fn worker_routes(token: String) -> impl Endpoint {
    Route::new()
        .at("/channels", post(channels))
        .at("/uploads", post(uploads))
        .at("/lease", post(lease))
        .at("/analyses/:id/heartbeat", post(heartbeat))
        .at("/analyses/:id/result", post(result))
        .around(move |next, request| guard(next, request, token.clone()))
}

pub fn admin_routes(token: String) -> impl Endpoint {
    Route::new()
        .at("/missed", poem::get(missed))
        .at("/segments/:id/review", post(review))
        .at("/videos/:id/reanalyse", post(reanalyse))
        .around(move |next, request| guard(next, request, token.clone()))
}

async fn guard<E: Endpoint>(
    next: std::sync::Arc<E>,
    request: Request,
    token: String,
) -> Result<Response> {
    let given = request
        .header("authorization")
        .and_then(|h| h.strip_prefix("Bearer "));
    if !given.is_some_and(|given| same(given.as_bytes(), token.as_bytes())) {
        return Err(StatusCode::UNAUTHORIZED.into());
    }
    next.call(request).await.map(IntoResponse::into_response)
}

/// Compares without revealing through timing where the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

#[handler]
async fn channels(app: Data<&App>) -> Result<Json<Vec<String>>> {
    let rows = db::channels(&app.db).await.map_err(fail)?;
    Ok(Json(rows.into_iter().map(|c| c.id).collect()))
}

#[handler]
async fn uploads(app: Data<&App>, uploads: Json<Vec<Upload>>) -> Result<StatusCode> {
    if !app.paused {
        db::add_uploads(&app.db, &uploads).await.map_err(fail)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[handler]
async fn lease(app: Data<&App>) -> Result<Response> {
    let job = if app.paused {
        None
    } else {
        db::lease(&app.db).await.map_err(fail)?
    };
    Ok(match job {
        Some(job) => Json(job).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

#[handler]
async fn heartbeat(app: Data<&App>, id: Path<i64>, token: Json<String>) -> Result<StatusCode> {
    let held = db::heartbeat(&app.db, id.0, &token).await.map_err(fail)?;
    Ok(if held {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::CONFLICT
    })
}

#[handler]
async fn result(app: Data<&App>, id: Path<i64>, body: Json<LeasedReport>) -> Result<StatusCode> {
    let done = db::finish(&app.db, id.0, &body.lease_token, &body.report)
        .await
        .map_err(fail)?;
    // A lost lease means another run owns the job, so there is nothing to retry.
    if let Some(video) = done {
        app.cache.forget(&video).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Missed {
    video_id: String,
    title: Option<String>,
    start_ms: i32,
    end_ms: i32,
    skippers: i32,
    viewers: i32,
    link: String,
}

#[handler]
async fn missed(app: Data<&App>) -> Result<Json<Vec<Missed>>> {
    let rows = db::missed_spots(&app.db).await.map_err(fail)?;
    let spots = rows.into_iter().map(|r| Missed {
        link: format!(
            "https://www.youtube.com/watch?v={}&t={}s",
            r.video_id,
            r.start_ms / 1000
        ),
        video_id: r.video_id,
        title: r.title,
        start_ms: r.start_ms,
        end_ms: r.end_ms,
        skippers: r.skippers,
        viewers: r.viewers,
    });
    Ok(Json(spots.collect()))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    None,
    Approved,
    Rejected,
}

#[handler]
async fn review(app: Data<&App>, id: Path<i64>, verdict: Json<Verdict>) -> Result<StatusCode> {
    let verdict = match verdict.0 {
        Verdict::None => "none",
        Verdict::Approved => "approved",
        Verdict::Rejected => "rejected",
    };
    let Some(video) = db::review(&app.db, id.0, verdict).await.map_err(fail)? else {
        return Ok(StatusCode::NOT_FOUND);
    };
    app.cache.forget(&video).await;
    Ok(StatusCode::NO_CONTENT)
}

#[handler]
async fn reanalyse(app: Data<&App>, id: Path<String>) -> Result<StatusCode> {
    let queued = db::reanalyse(&app.db, &id).await.map_err(fail)?;
    Ok(if queued {
        StatusCode::ACCEPTED
    } else {
        StatusCode::NOT_FOUND
    })
}
