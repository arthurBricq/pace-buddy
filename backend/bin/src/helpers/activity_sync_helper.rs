use std::collections::HashSet;

use actix_web::web;
use chrono::{DateTime, Duration, Utc};
use storage::Storage;
use uuid::Uuid;

use crate::helpers::strava_token_helper::get_valid_access_token;
use crate::state::AppState;
use domain::DomainError;
use strava_client::conversions::strava_activity_to_domain;

/// Each reconciliation re-scans this much history before the last checkpoint.
/// It catches activities uploaded late with an older start date, and edits or
/// deletions whose webhook was missed while the server was down. One page of
/// the Strava list endpoint (200 activities) usually covers it.
pub const RECONCILE_OVERLAP_DAYS: i64 = 30;

/// How often every linked athlete is reconciled in the background.
pub const RECONCILE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// How often failed syncs are retried between two periodic reconciliations.
/// Strava's short-term rate limit resets every 15 minutes.
const RECONCILE_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Delay before the first reconciliation after startup, so the HTTP server is
/// up and webhook redeliveries can land first.
const STARTUP_RECONCILE_DELAY: std::time::Duration = std::time::Duration::from_secs(30);

/// Completed webhook events are kept this long for debugging.
const WEBHOOK_EVENT_RETENTION_DAYS: i64 = 14;

/// Result of a synchronization run.
pub struct SyncOutcome {
    /// Activities returned by Strava for the window and written locally.
    pub synced: usize,
    /// Local activities confirmed gone from Strava and deleted.
    pub deleted: usize,
    /// Strava IDs that were not stored before this run. Used by the post-sync
    /// interval-parsing hook, which looks canonical rows up by
    /// `(strava_id, user_id)` because `upsert_activities` preserves existing
    /// UUIDs on conflict.
    pub new_strava_ids: Vec<i64>,
}

pub enum SyncRun {
    AlreadyRunning,
    Completed(SyncOutcome),
}

/// Synchronize the activities that started in `(after, before)` (both
/// optional, epoch seconds) and make the local copy match Strava:
///
/// - every listed activity is upserted (local IDs, tags and derived data of
///   existing rows are preserved);
/// - a stored activity in the window that Strava no longer lists is checked
///   individually and deleted only if Strava answers 404. A pagination shift
///   therefore never deletes data.
///
/// Idempotent: an interrupted run can simply be repeated.
pub async fn sync_window(
    state: &AppState,
    user_id: Uuid,
    after: Option<i64>,
    before: Option<i64>,
) -> Result<SyncOutcome, DomainError> {
    log::info!(
        "Starting Strava sync user={} after={:?} before={:?}",
        user_id,
        after,
        before
    );

    let fetch_started = Utc::now();
    let from = after.and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0));
    let to = before.and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0));
    let local_refs = state
        .storage
        .list_activity_strava_refs(user_id, from, to)
        .await?;

    let access_token =
        get_valid_access_token(&state.storage, &state.strava_client, user_id).await?;

    let mut all_activities = Vec::new();
    let mut page = 1u32;
    let per_page = 200u32;

    loop {
        log::info!(
            "Fetching Strava activities page {page} for user {}",
            user_id
        );
        let strava_activities = state
            .strava_client
            .get_activities(&access_token, page, per_page, after, before)
            .await?;

        let count = strava_activities.len();
        log::info!(
            "Got {count} activities from Strava (page {page}) for user {}",
            user_id
        );

        let domain_activities: Vec<_> = strava_activities
            .iter()
            .map(|sa| strava_activity_to_domain(sa, user_id))
            .collect();

        all_activities.extend(domain_activities);

        if (count as u32) < per_page {
            break;
        }
        page += 1;
    }

    let total = all_activities.len();
    let fetched_ids: HashSet<i64> = all_activities.iter().map(|a| a.strava_id).collect();
    let local_ids: HashSet<i64> = local_refs.iter().map(|(id, _)| *id).collect();
    let new_strava_ids: Vec<i64> = fetched_ids.difference(&local_ids).copied().collect();
    state.storage.upsert_activities(&all_activities).await?;

    // Rows created after the fetch started may come from a concurrent webhook
    // and legitimately be missing from the list we fetched.
    let missing: Vec<i64> = local_refs
        .iter()
        .filter(|(id, created_at)| !fetched_ids.contains(id) && *created_at < fetch_started)
        .map(|(id, _)| *id)
        .collect();
    let mut deleted = 0usize;
    for strava_id in missing {
        match state
            .strava_client
            .get_activity(&access_token, strava_id)
            .await
        {
            Ok(sa) => {
                // Still on Strava: the list was shifted by a concurrent change.
                state
                    .storage
                    .upsert_activities(&[strava_activity_to_domain(&sa, user_id)])
                    .await?;
            }
            Err(DomainError::NotFound(_)) => {
                log::info!(
                    "Strava activity {strava_id} is gone, deleting it locally for user {user_id}"
                );
                state
                    .storage
                    .delete_activity_by_strava_id(strava_id, user_id)
                    .await?;
                deleted += 1;
            }
            Err(e) => return Err(e),
        }
    }

    if let Some(mas_kmh) = state.recompute_user_mas_from_races(user_id).await? {
        log::info!(
            "Updated MAS after sync user={} mas_kmh={:.4}",
            user_id,
            mas_kmh
        );
    }

    log::info!(
        "Strava sync complete for user {}: {total} listed, {} new, {deleted} deleted",
        user_id,
        new_strava_ids.len()
    );
    Ok(SyncOutcome {
        synced: total,
        deleted,
        new_strava_ids,
    })
}

/// Bring the user's activities up to date from the durable checkpoint.
///
/// Without a checkpoint (new account, or a database created before
/// checkpoints existed) the whole history is reconciled once. The checkpoint
/// only advances after all writes of the run succeeded, and it is the time
/// the run *started*, so anything uploaded during the run is covered next time.
pub async fn reconcile_user(state: &AppState, user_id: Uuid) -> Result<SyncOutcome, DomainError> {
    let started = Utc::now();
    let checkpoint = state
        .storage
        .get_strava_sync_state(user_id)
        .await?
        .and_then(|s| s.reconciled_until);
    let after = checkpoint.map(|c| (c - Duration::days(RECONCILE_OVERLAP_DAYS)).timestamp());

    let outcome = sync_window(state, user_id, after, None).await?;
    state
        .storage
        .record_strava_sync_success(user_id, started)
        .await?;
    Ok(outcome)
}

/// Run a synchronization under the per-user sync lock and record failures
/// durably. Without a window it reconciles from the checkpoint; an explicit
/// window is a bounded repair that does not move the checkpoint.
pub async fn run_user_sync(
    app: &web::Data<AppState>,
    user_id: Uuid,
    after: Option<i64>,
    before: Option<i64>,
) -> Result<SyncRun, DomainError> {
    if !app.try_begin_activities_sync(user_id).await {
        return Ok(SyncRun::AlreadyRunning);
    }
    // Everything below, including recording the outcome, happens under the
    // lock: Disconnect, deauthorization and activity webhooks take the same
    // lock, so they never interleave with a sync's fetch-then-write.
    let result = run_locked_sync(app, user_id, after, before).await;
    app.end_activities_sync(user_id).await;

    let outcome = result?;
    spawn_post_sync_interval_parsing(app.clone(), user_id, outcome.new_strava_ids.clone());
    Ok(SyncRun::Completed(outcome))
}

/// Body of `run_user_sync`; the caller holds the per-user sync lock.
async fn run_locked_sync(
    app: &web::Data<AppState>,
    user_id: Uuid,
    after: Option<i64>,
    before: Option<i64>,
) -> Result<SyncOutcome, DomainError> {
    // Disconnected (possibly while we waited): nothing to sync, and no
    // state must be written for this user.
    let token = app.storage.get_strava_token(user_id).await?;

    let reconcile = after.is_none() && before.is_none();
    let result = if reconcile {
        reconcile_user(app, user_id).await
    } else {
        sync_window(app, user_id, after, before).await
    };

    match &result {
        Ok(_) if reconcile => {
            // Strava is reachable again: give webhook events that exhausted
            // their retries another attempt. This covers updates to activities
            // older than the reconciliation overlap.
            match app
                .storage
                .requeue_failed_strava_webhook_events(token.strava_athlete_id)
                .await
            {
                Ok(0) => {}
                Ok(n) => {
                    log::info!("Requeued {n} failed webhook event(s) for user {user_id}");
                    app.webhook_events.notify_one();
                }
                Err(e) => log::warn!("Could not requeue failed webhook events: {e}"),
            }
        }
        Ok(_) => {}
        Err(e) => {
            if let Err(store_err) = app
                .storage
                .record_strava_sync_failure(user_id, &e.to_string())
                .await
            {
                log::warn!("Could not record sync failure for user {user_id}: {store_err}");
            }
        }
    }
    result
}

/// Run `run_user_sync` in the background, logging the result.
pub fn spawn_user_sync(app: web::Data<AppState>, user_id: Uuid) {
    tokio::spawn(async move {
        match run_user_sync(&app, user_id, None, None).await {
            Ok(SyncRun::AlreadyRunning) => log::info!(
                "Background Strava sync skipped for user {user_id}: another sync is running"
            ),
            Ok(SyncRun::Completed(outcome)) => log::info!(
                "Background Strava sync complete for user {user_id}: {} listed, {} new, {} deleted",
                outcome.synced,
                outcome.new_strava_ids.len(),
                outcome.deleted
            ),
            Err(e) => log::error!("Background Strava sync failed for user {user_id}: {e}"),
        }
    });
}

/// Reconcile every athlete with a Strava link, one after the other. With
/// `only_failed`, only those whose latest sync failed.
async fn reconcile_users(app: &web::Data<AppState>, only_failed: bool) {
    let users = match app.storage.list_users().await {
        Ok(users) => users,
        Err(e) => {
            log::warn!("Reconciliation: could not list users: {e}");
            return;
        }
    };

    for user in users {
        if app.storage.get_strava_token(user.id).await.is_err() {
            continue;
        }
        if only_failed {
            match app.storage.get_strava_sync_state(user.id).await {
                Ok(Some(s)) if s.last_attempt_failed() => {
                    log::info!("Retrying failed Strava sync for user {}", user.id)
                }
                _ => continue,
            }
        }
        match run_user_sync(app, user.id, None, None).await {
            Ok(SyncRun::AlreadyRunning) => {}
            Ok(SyncRun::Completed(outcome)) => log::info!(
                "Reconciled user {}: {} listed, {} new, {} deleted",
                user.id,
                outcome.synced,
                outcome.new_strava_ids.len(),
                outcome.deleted
            ),
            Err(e) => log::warn!("Reconciliation failed for user {}: {e}", user.id),
        }
    }

    let cutoff = Utc::now() - Duration::days(WEBHOOK_EVENT_RETENTION_DAYS);
    match app
        .storage
        .purge_completed_strava_webhook_events(cutoff)
        .await
    {
        Ok(0) => {}
        Ok(n) => log::info!("Purged {n} processed Strava webhook event(s)"),
        Err(e) => log::warn!("Webhook event purge failed: {e}"),
    }
}

/// Catch up shortly after startup, then reconcile periodically, retrying
/// failed syncs in between. This is the safety net for any downtime, lost
/// webhook, or failed event.
pub fn spawn_periodic_reconciliation(app: web::Data<AppState>) {
    tokio::spawn(async move {
        tokio::time::sleep(STARTUP_RECONCILE_DELAY).await;
        let mut full = tokio::time::interval(RECONCILE_INTERVAL);
        let mut retry = tokio::time::interval(RECONCILE_RETRY_INTERVAL);
        retry.reset();
        loop {
            tokio::select! {
                _ = full.tick() => {
                    log::info!("Starting Strava reconciliation for all linked athletes");
                    reconcile_users(&app, false).await;
                    retry.reset();
                }
                _ = retry.tick() => reconcile_users(&app, true).await,
            }
        }
    });
}

/// Parse intervals for newly imported activities.
///
/// Each strava_id is looked up canonically by `(strava_id, user_id)`
/// (because `upsert_activities` preserves existing UUIDs on conflict, our
/// in-memory Activity objects don't always carry the right id), then filtered
/// to `sport_type == "Run"`, then handed to `resolve_intervals`.
///
/// `resolve_intervals` short-circuits when an interval result is already
/// cached, so re-syncing the same activity is essentially free. Older
/// activities (not in `strava_ids`) get parsed lazily when the user opens
/// their detail page. So do the remaining ones when Strava's rate limit is
/// reached: parsing stops there instead of competing with the next sync.
pub fn spawn_post_sync_interval_parsing(
    app: web::Data<AppState>,
    user_id: Uuid,
    strava_ids: Vec<i64>,
) {
    if strava_ids.is_empty() {
        return;
    }

    tokio::spawn(async move {
        let total = strava_ids.len();
        let (mut ok, mut skipped, mut failed) = (0usize, 0usize, 0usize);

        for strava_id in strava_ids {
            let activity = match app
                .storage
                .get_activity_by_strava_id(strava_id, user_id)
                .await
            {
                Ok(a) => a,
                Err(e) => {
                    log::warn!(
                        "post-sync interval parsing: lookup failed for strava_id {strava_id}: {e}"
                    );
                    failed += 1;
                    continue;
                }
            };

            if activity.sport_type != "Run" {
                skipped += 1;
                continue;
            }

            match app.resolve_intervals(&activity, None, None).await {
                Ok(_) => ok += 1,
                Err(DomainError::StravaRateLimited) => {
                    log::warn!("post-sync interval parsing stopped: Strava rate limit reached");
                    break;
                }
                Err(e) => {
                    log::warn!(
                        "post-sync interval parse failed for activity {}: {}",
                        activity.id,
                        e
                    );
                    failed += 1;
                }
            }
        }

        log::info!(
            "Post-sync interval parsing for user {}: total={} parsed_or_cached={} non_run_skipped={} failed={}",
            user_id,
            total,
            ok,
            skipped,
            failed
        );
    });
}
