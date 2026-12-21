//! Durable processing of Strava webhook events and supervision of the
//! webhook subscription.
//!
//! Events are persisted by the HTTP handler before Strava gets its 200, then
//! processed here by a single worker. Each event re-reads the current state
//! from Strava, so redelivered or out-of-order events are harmless. Failures
//! are retried with exponential backoff and survive restarts. Periodic
//! reconciliation (`activity_sync_helper`) remains the safety net for events
//! that exhaust their retries or were never delivered.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use actix_web::web;
use chrono::{Duration, Utc};
use domain::{DomainError, StravaWebhookEvent};
use storage::Storage;
use strava_client::conversions::strava_activity_to_domain;
use strava_client::StravaClient;

use crate::helpers::strava_token_helper::get_valid_access_token;
use crate::state::AppState;

/// Attempts before an event is marked failed. With the backoff below that is
/// roughly four hours of retries, enough to ride out Strava 429 windows.
const MAX_WEBHOOK_ATTEMPTS: i32 = 8;

/// The worker also polls on this period so retries become due without a new
/// event arriving.
const WEBHOOK_POLL_INTERVAL: StdDuration = StdDuration::from_secs(30);

/// How often an existing subscription is re-verified.
const SUBSCRIPTION_CHECK_INTERVAL: StdDuration = StdDuration::from_secs(12 * 60 * 60);
const SUBSCRIPTION_MAX_RETRY_DELAY: StdDuration = StdDuration::from_secs(60 * 60);

/// Delay before attempt `attempts + 1`: 1, 2, 4, ... 128 minutes.
fn retry_delay(attempts: i32) -> Duration {
    Duration::minutes(1i64 << (attempts - 1).clamp(0, 7))
}

pub fn spawn_webhook_worker(app: web::Data<AppState>) {
    tokio::spawn(async move {
        loop {
            drain_due_events(&app).await;
            tokio::select! {
                _ = app.webhook_events.notified() => {}
                _ = tokio::time::sleep(WEBHOOK_POLL_INTERVAL) => {}
            }
        }
    });
}

async fn drain_due_events(app: &web::Data<AppState>) {
    loop {
        let queued = match app.storage.next_due_strava_webhook_event(Utc::now()).await {
            Ok(Some(queued)) => queued,
            Ok(None) => return,
            Err(e) => {
                log::warn!("Webhook worker: could not read queue: {e}");
                return;
            }
        };

        let result = match process_event(app, &queued.event).await {
            Ok(()) => app.storage.complete_strava_webhook_event(queued.id).await,
            Err(e) => {
                let attempts = queued.attempts + 1;
                let retry_at =
                    (attempts < MAX_WEBHOOK_ATTEMPTS).then(|| Utc::now() + retry_delay(attempts));
                log::warn!(
                    "Webhook event {} ({}:{} object={}) failed on attempt {attempts}: {e}; {}",
                    queued.id,
                    queued.event.object_type,
                    queued.event.aspect_type,
                    queued.event.object_id,
                    match retry_at {
                        Some(at) => format!("retrying at {at}"),
                        None => "giving up, reconciliation will cover it".to_string(),
                    }
                );
                app.storage
                    .fail_strava_webhook_event_attempt(queued.id, &e.to_string(), retry_at)
                    .await
            }
        };

        if let Err(e) = result {
            // Leave the event pending; it is retried on the next poll.
            log::warn!("Webhook worker: could not update event {}: {e}", queued.id);
            return;
        }
    }
}

async fn process_event(
    app: &web::Data<AppState>,
    event: &StravaWebhookEvent,
) -> Result<(), DomainError> {
    let user_id = match app
        .storage
        .get_strava_token_by_athlete_id(event.owner_id)
        .await
    {
        Ok(token) => token.user_id,
        Err(DomainError::NotFound(_)) => {
            log::info!(
                "Webhook: ignoring event for unknown or disconnected athlete {}",
                event.owner_id
            );
            return Ok(());
        }
        Err(e) => return Err(e),
    };

    match (event.object_type.as_str(), event.aspect_type.as_str()) {
        ("activity", aspect @ ("create" | "update" | "delete")) => {
            // Serialize with syncs: a reconciliation that listed this activity
            // before the change must not write its stale copy afterwards.
            app.begin_activities_sync(user_id).await;
            let result = apply_activity_event(app, user_id, event.object_id, aspect).await;
            app.end_activities_sync(user_id).await;
            result?;
        }
        ("athlete", "update") => {
            let updates: HashMap<String, serde_json::Value> =
                serde_json::from_str(&event.updates_json).unwrap_or_default();
            if updates.get("authorized").and_then(|v| v.as_str()) == Some("false") {
                log::info!(
                    "Webhook: athlete {} deauthorized, cleaning up user {}",
                    event.owner_id,
                    user_id
                );
                // Wait for any running sync so it cannot re-insert activities
                // after the cleanup.
                app.begin_activities_sync(user_id).await;
                let result = app.storage.delete_strava_data(user_id).await;
                app.end_activities_sync(user_id).await;
                result?;
                log::info!("Webhook: strava data deleted for user {}", user_id);
            }
        }
        _ => {
            log::debug!(
                "Webhook: ignoring event {}:{}",
                event.object_type,
                event.aspect_type
            );
        }
    }

    Ok(())
}

/// Apply an activity webhook. The caller holds the user's sync lock.
async fn apply_activity_event(
    app: &web::Data<AppState>,
    user_id: uuid::Uuid,
    strava_id: i64,
    aspect: &str,
) -> Result<(), DomainError> {
    // The athlete may have been disconnected while we waited for the lock.
    if let Err(DomainError::NotFound(_)) = app.storage.get_strava_token(user_id).await {
        log::info!("Webhook: user {user_id} was disconnected, ignoring activity {strava_id}");
        return Ok(());
    }

    if aspect == "delete" {
        log::info!("Webhook: deleting activity {strava_id} for user {user_id}");
        app.storage
            .delete_activity_by_strava_id(strava_id, user_id)
            .await?;
    } else {
        log::info!("Webhook: syncing activity {strava_id} for user {user_id}");
        let access_token =
            get_valid_access_token(&app.storage, &app.strava_client, user_id).await?;
        match app
            .strava_client
            .get_activity(&access_token, strava_id)
            .await
        {
            Ok(strava_activity) => {
                let domain_activity = strava_activity_to_domain(&strava_activity, user_id);
                app.storage.upsert_activities(&[domain_activity]).await?;
            }
            Err(DomainError::NotFound(_)) => {
                // Deleted (or made inaccessible) after this event was sent.
                log::info!(
                    "Webhook: activity {strava_id} no longer exists on Strava, deleting locally"
                );
                app.storage
                    .delete_activity_by_strava_id(strava_id, user_id)
                    .await?;
            }
            Err(e) => return Err(e),
        }
    }
    app.recompute_user_mas_from_races(user_id).await?;
    Ok(())
}

fn is_local_callback(callback_url: &str) -> bool {
    callback_url.contains("://localhost") || callback_url.contains("://127.0.0.1")
}

/// Strava allows one webhook subscription per application. Ensure it points at
/// this instance. A subscription for a different callback is only replaced
/// when `replace_existing` is set, so a local or staging run sharing the
/// application cannot steal the hosted instance's webhooks.
async fn ensure_subscription(
    client: &StravaClient,
    callback_url: &str,
    verify_token: &str,
    replace_existing: bool,
) -> Result<(), DomainError> {
    let subs = client.view_webhook_subscriptions().await?;

    if let Some(sub) = subs
        .iter()
        .find(|s| s.callback_url.as_deref() == Some(callback_url))
    {
        log::info!("Strava webhook subscription verified (id={})", sub.id);
        return Ok(());
    }

    if !subs.is_empty() {
        if !replace_existing {
            log::error!(
                "The Strava application already has a webhook subscription for {:?}, not {}. \
                 Leaving it in place. Set STRAVA_WEBHOOK_REPLACE_EXISTING=true on the instance \
                 that should own the subscription.",
                subs.iter()
                    .map(|s| s.callback_url.clone())
                    .collect::<Vec<_>>(),
                callback_url
            );
            return Ok(());
        }
        for sub in subs {
            log::warn!(
                "Replacing Strava webhook subscription id={} callback_url={:?}",
                sub.id,
                sub.callback_url
            );
            client.delete_webhook_subscription(sub.id).await?;
        }
    }

    let sub = client
        .create_webhook_subscription(callback_url, verify_token)
        .await?;
    log::info!("Strava webhook subscription created (id={})", sub.id);
    Ok(())
}

/// Verify the subscription at startup and periodically; retry with backoff on
/// failure.
pub fn spawn_subscription_supervisor(
    client: Arc<StravaClient>,
    callback_url: String,
    verify_token: String,
    replace_existing: bool,
) {
    if is_local_callback(&callback_url) {
        log::warn!(
            "Strava webhook callback {callback_url} is local and unreachable by Strava; \
             skipping subscription management. Reconciliation keeps data up to date."
        );
        return;
    }

    tokio::spawn(async move {
        // Give the HTTP server a head start so Strava's validation callback succeeds.
        tokio::time::sleep(StdDuration::from_secs(5)).await;
        let mut retry_delay = StdDuration::from_secs(60);
        loop {
            match ensure_subscription(&client, &callback_url, &verify_token, replace_existing).await
            {
                Ok(()) => {
                    retry_delay = StdDuration::from_secs(60);
                    tokio::time::sleep(SUBSCRIPTION_CHECK_INTERVAL).await;
                }
                Err(e) => {
                    log::error!(
                        "Strava webhook subscription check failed: {e}; retrying in {}s",
                        retry_delay.as_secs()
                    );
                    tokio::time::sleep(retry_delay).await;
                    retry_delay = (retry_delay * 2).min(SUBSCRIPTION_MAX_RETRY_DELAY);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_grows_exponentially_and_is_capped() {
        assert_eq!(retry_delay(1), Duration::minutes(1));
        assert_eq!(retry_delay(2), Duration::minutes(2));
        assert_eq!(retry_delay(4), Duration::minutes(8));
        assert_eq!(retry_delay(8), Duration::minutes(128));
        assert_eq!(retry_delay(20), Duration::minutes(128));
    }

    #[test]
    fn local_callbacks_are_detected() {
        assert!(is_local_callback(
            "http://localhost:5173/api/strava/webhook"
        ));
        assert!(is_local_callback(
            "http://127.0.0.1:8080/api/strava/webhook"
        ));
        assert!(!is_local_callback(
            "https://pace-buddy.fly.dev/api/strava/webhook"
        ));
    }
}
