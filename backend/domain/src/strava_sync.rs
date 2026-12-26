use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A Strava webhook event as received on `POST /api/strava/webhook`.
///
/// Events are persisted before the webhook is acknowledged so they survive
/// crashes and restarts. `(object_type, object_id, aspect_type, owner_id,
/// event_time)` identifies an event for deduplication of Strava redeliveries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StravaWebhookEvent {
    pub object_type: String,
    pub object_id: i64,
    pub aspect_type: String,
    pub owner_id: i64,
    pub event_time: i64,
    /// Raw JSON of the event's `updates` map.
    pub updates_json: String,
}

/// A persisted webhook event that still has to be processed.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedStravaWebhookEvent {
    pub id: i64,
    pub attempts: i32,
    pub event: StravaWebhookEvent,
}

/// Webhook queue counters for one athlete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct StravaWebhookBacklog {
    /// Events waiting for (re)processing.
    pub pending: i64,
    /// Events that exhausted their retries. Periodic reconciliation still
    /// covers the activities they referred to.
    pub failed: i64,
}

/// Durable per-user Strava reconciliation progress.
#[derive(Debug, Clone, PartialEq)]
pub struct StravaSyncState {
    pub user_id: Uuid,
    /// Every activity that started before this instant has been reconciled
    /// against Strava. Independent of the stored activity dates, so a webhook
    /// for a newer activity never moves it.
    pub reconciled_until: Option<DateTime<Utc>>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
}

impl StravaSyncState {
    /// Whether the latest attempt failed, i.e. nothing succeeded since.
    pub fn last_attempt_failed(&self) -> bool {
        self.last_error_at
            .is_some_and(|err_at| self.last_success_at.is_none_or(|ok| err_at > ok))
    }
}
