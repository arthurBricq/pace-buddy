use actix_web::{web, HttpResponse};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use storage::Storage;
use uuid::Uuid;

use crate::errors::AppError;
use crate::helpers::activity_description::{build_activity_description, ActivityDescriptionMode};
use crate::helpers::activity_sync_helper::{run_user_sync, SyncRun};
use crate::helpers::mas_estimator::list_race_activities;
use crate::helpers::strava_data_helper::{
    fetch_polyline, load_and_cache_laps, load_and_cache_streams,
};
use crate::middleware::AuthenticatedUser;
use crate::state::intervals::IntervalAlgorithmSelection;
use crate::state::AppState;
use domain::{ActivityTag, DomainError};

/// Without `after`/`before`, reconciles from the durable checkpoint (with
/// overlap). With a window, performs a bounded repair of that window without
/// moving the checkpoint.
#[derive(Deserialize)]
pub struct SyncRequest {
    pub after: Option<i64>,
    pub before: Option<i64>,
}

pub async fn sync_activities(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
    body: web::Json<SyncRequest>,
) -> Result<HttpResponse, AppError> {
    log::info!(
        "POST /activities/sync user={} after={:?} before={:?}",
        user.user_id,
        body.after,
        body.before
    );

    match run_user_sync(&state, user.user_id, body.after, body.before).await? {
        SyncRun::AlreadyRunning => {
            log::info!(
                "Sync already running for user {}, returning early",
                user.user_id
            );
            Ok(HttpResponse::Ok().json(serde_json::json!({
                "synced": 0,
                "already_running": true,
            })))
        }
        SyncRun::Completed(outcome) => Ok(HttpResponse::Ok().json(serde_json::json!({
            "synced": outcome.synced,
            "deleted": outcome.deleted,
        }))),
    }
}

/// Sync status, from durable state so it survives restarts. Never includes
/// credentials.
pub async fn sync_status(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
) -> Result<HttpResponse, AppError> {
    let sync_state = state.storage.get_strava_sync_state(user.user_id).await?;
    let backlog = match state.storage.get_strava_token(user.user_id).await {
        Ok(token) => Some(
            state
                .storage
                .get_strava_webhook_backlog(token.strava_athlete_id)
                .await?,
        ),
        Err(_) => None,
    };

    let last_success_at = sync_state.as_ref().and_then(|s| s.last_success_at);
    let last_error_at = sync_state.as_ref().and_then(|s| s.last_error_at);
    let failed = last_error_at.is_some_and(|err_at| last_success_at.is_none_or(|ok| err_at > ok));

    let (status, error) = if state.is_activities_sync_running(user.user_id).await {
        ("running", None)
    } else if failed {
        (
            "failed",
            sync_state.as_ref().and_then(|s| s.last_error.clone()),
        )
    } else if last_success_at.is_some() {
        ("finished", None)
    } else {
        ("idle", None)
    };

    Ok(HttpResponse::Ok().json(serde_json::json!({
        "status": status,
        "error": error,
        "last_success_at": last_success_at,
        "reconciled_until": sync_state.as_ref().and_then(|s| s.reconciled_until),
        "last_error_at": last_error_at,
        "webhook_backlog": backlog,
    })))
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn list_activities(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
    query: web::Query<ListQuery>,
) -> Result<HttpResponse, AppError> {
    let limit = query.limit.unwrap_or(50).min(200);
    let offset = query.offset.unwrap_or(0);

    log::debug!(
        "GET /activities user={} limit={limit} offset={offset}",
        user.user_id
    );

    let activities = state
        .storage
        .get_activities(user.user_id, limit, offset)
        .await?;

    log::debug!("Returning {} activities", activities.len());

    Ok(HttpResponse::Ok().json(activities))
}

/// All race-tagged activities, unpaginated, so older races are never dropped.
pub async fn list_races(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
) -> Result<HttpResponse, AppError> {
    log::debug!("GET /activities/races user={}", user.user_id);
    let races = list_race_activities(state.storage.as_ref(), user.user_id).await?;
    Ok(HttpResponse::Ok().json(races))
}

pub async fn get_activity(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
    path: web::Path<Uuid>,
    query: web::Query<GetActivityQuery>,
) -> Result<HttpResponse, AppError> {
    let activity_id = path.into_inner();
    log::info!("GET /activities/{activity_id} user={}", user.user_id);

    let mut activity = state
        .storage
        .get_activity(activity_id, user.user_id)
        .await?;

    // --- Streams: serve from cache, re-fetch if purged/empty ---
    let mut streams = state
        .storage
        .get_streams(activity_id)
        .await
        .unwrap_or_default();
    if streams.is_empty() {
        match load_and_cache_streams(&state, &activity).await {
            Ok(s) => streams = s,
            Err(e) => log::warn!("Failed to load streams for activity {activity_id}: {e}"),
        }
    }

    // --- Laps: serve from cache, re-fetch if empty ---
    let mut laps = state
        .storage
        .get_laps(activity_id)
        .await
        .unwrap_or_default();
    if laps.is_empty() {
        match load_and_cache_laps(&state, &activity).await {
            Ok(l) => laps = l,
            Err(e) => log::warn!("Failed to load laps for activity {activity_id}: {e}"),
        }
    }

    // --- Polyline: always fetch on demand (never persisted) ---
    if let Ok(polyline) = fetch_polyline(&state, &activity).await {
        activity.summary_polyline = polyline;
    }

    let description = if let Some(raw_mode) = query.description_mode.as_deref() {
        let mode = ActivityDescriptionMode::from_str(raw_mode)?;
        Some(build_activity_description(state.get_ref(), user.user_id, activity_id, mode).await?)
    } else {
        None
    };

    Ok(HttpResponse::Ok().json(serde_json::json!({
        "activity": activity,
        "streams": streams,
        "laps": laps,
        "description": description,
    })))
}

#[derive(Deserialize)]
pub struct TagUpdateRequest {
    pub tag: String,
}

#[derive(Deserialize)]
pub struct GetActivityQuery {
    pub description_mode: Option<String>,
}

#[derive(Deserialize)]
pub struct IntervalsQuery {
    pub algorithm: Option<String>,
}

#[derive(Serialize)]
struct IntervalResponse {
    algorithm: String,
    #[serde(flatten)]
    result: intervals::types::IntervalResult,
}

pub async fn get_intervals(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
    path: web::Path<Uuid>,
    query: web::Query<IntervalsQuery>,
) -> Result<HttpResponse, AppError> {
    let activity_id = path.into_inner();
    let requested_algorithm = query
        .algorithm
        .as_deref()
        .map(IntervalAlgorithmSelection::from_str)
        .transpose()?;

    log::info!(
        "GET /activities/{activity_id}/intervals user={} algorithm={}",
        user.user_id,
        requested_algorithm
            .map(|a| a.as_str())
            .unwrap_or("<from-cache-or-default>")
    );

    let activity = state
        .storage
        .get_activity(activity_id, user.user_id)
        .await?;

    match state
        .resolve_intervals(&activity, requested_algorithm, None)
        .await
    {
        Ok(resolution) => Ok(HttpResponse::Ok().json(IntervalResponse {
            algorithm: resolution.algorithm.as_str().to_string(),
            result: resolution.result,
        })),
        Err(e) => {
            log::warn!("Interval parsing failed for {activity_id}: {e}");
            Ok(HttpResponse::Ok().json(serde_json::json!({
                "algorithm": requested_algorithm
                    .unwrap_or_default()
                    .as_str(),
                "segments": [],
                "reps": [],
                "is_interval_workout": false,
                "interval_score": 0.0,
                "threshold_speed_mps": 0.0,
                "cluster_low_mps": 0.0,
                "cluster_high_mps": 0.0,
            })))
        }
    }
}

pub async fn update_tag(
    state: web::Data<AppState>,
    user: AuthenticatedUser,
    path: web::Path<Uuid>,
    body: web::Json<TagUpdateRequest>,
) -> Result<HttpResponse, AppError> {
    let activity_id = path.into_inner();
    log::info!(
        "PATCH /activities/{activity_id}/tag user={} tag={}",
        user.user_id,
        body.tag
    );

    let tag: ActivityTag = body
        .tag
        .parse()
        .map_err(|e: String| DomainError::BadRequest(e))?;

    state
        .storage
        .update_activity_tag(activity_id, user.user_id, tag)
        .await?;

    Ok(HttpResponse::Ok().json(serde_json::json!({
        "status": "ok",
    })))
}
