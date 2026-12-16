use chrono::{DateTime, Duration, Utc};
use domain::{DomainError, StravaToken};
use std::sync::Arc;
use storage::{SqliteStorage, Storage};
use strava_client::StravaClient;
use tokio::sync::Mutex;
use uuid::Uuid;

/// Serializes token refreshes. Strava rotates refresh tokens, so two
/// concurrent refreshes (webhook worker, reconciliation, a page load) could
/// otherwise race and persist a stale refresh token. A single lock is plenty
/// for a personal instance.
static REFRESH_LOCK: Mutex<()> = Mutex::const_new(());

/// Refresh slightly before the real expiry so a token never expires mid-sync.
const EXPIRY_MARGIN_SECONDS: i64 = 60;

fn needs_refresh(token: &StravaToken) -> bool {
    Utc::now() + Duration::seconds(EXPIRY_MARGIN_SECONDS) >= token.expires_at
}

/// Get a valid (non-expired) access token for the user.
/// Automatically refreshes if expired.
pub async fn get_valid_access_token(
    storage: &Arc<SqliteStorage>,
    strava_client: &Arc<StravaClient>,
    user_id: Uuid,
) -> Result<String, DomainError> {
    let token = storage.get_strava_token(user_id).await?;
    if !needs_refresh(&token) {
        return Ok(token.access_token);
    }

    let _guard = REFRESH_LOCK.lock().await;

    // Another task may have refreshed while we waited: re-read the persisted
    // token and only refresh if it is still expired.
    let token = storage.get_strava_token(user_id).await?;
    if !needs_refresh(&token) {
        return Ok(token.access_token);
    }

    let refreshed = strava_client.refresh_token(&token.refresh_token).await?;

    let new_token = StravaToken {
        user_id,
        strava_athlete_id: token.strava_athlete_id,
        access_token: refreshed.access_token.clone(),
        refresh_token: refreshed.refresh_token,
        expires_at: DateTime::<Utc>::from_timestamp(refreshed.expires_at, 0)
            .unwrap_or_else(Utc::now),
    };

    storage.upsert_strava_token(&new_token).await?;

    Ok(refreshed.access_token)
}
