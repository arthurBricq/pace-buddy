use std::collections::HashSet;
use std::sync::Arc;

use crate::adapters::coach_memory_store_adapter::CoachMemoryStorageAdapter;
use crate::helpers::mas_estimator::{list_race_activities, LastRaceEstimator, MasEstimator};
use auth::JwtService;
use coach_memory::CoachMemory as CoachMemoryService;
use domain::DomainError;
use llm::open_router::OpenRouterClient;
use storage::{SqliteStorage, Storage};
use strava_client::StravaClient;
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

/// Helpers related to intervals
pub(crate) mod intervals;

pub type AppCoachMemory = CoachMemoryService<CoachMemoryStorageAdapter>;

pub struct AppState {
    pub storage: Arc<SqliteStorage>,
    pub coach_memory: Arc<AppCoachMemory>,
    pub strava_client: Arc<StravaClient>,
    pub jwt: Arc<JwtService>,
    pub frontend_url: String,
    pub llm_client: Option<Arc<OpenRouterClient>>,
    pub strava_webhook_verify_token: Option<String>,
    pub admin_strava_athlete_id: Option<i64>,
    pub quota_markup_ratio: f64,
    pub mas_estimator: Arc<LastRaceEstimator>,
    /// Users with a sync currently running in this process. Durable sync
    /// progress and failures live in the `strava_sync_state` table.
    pub syncing_activity_users: Arc<Mutex<HashSet<Uuid>>>,
    /// Wakes the webhook worker when a new event has been persisted.
    pub webhook_events: Arc<Notify>,
}

impl AppState {
    /// Computes the cost in user quotas
    pub(crate) fn cost_to_user_quota(&self, real: f64) -> f64 {
        real * self.quota_markup_ratio
    }

    /// Recompute MAS from current race-tagged activities and persist it.
    /// Returns the new MAS value when one can be estimated.
    pub async fn recompute_user_mas_from_races(
        &self,
        user_id: Uuid,
    ) -> Result<Option<f64>, DomainError> {
        let races = list_race_activities(self.storage.as_ref(), user_id).await?;
        let mas_kmh = MasEstimator::estimate(self.mas_estimator.as_ref(), &races);
        if let Some(mas_kmh) = mas_kmh {
            self.storage.update_user_mas(user_id, Some(mas_kmh)).await?;
        }
        Ok(mas_kmh)
    }

    pub async fn try_begin_activities_sync(&self, user_id: Uuid) -> bool {
        self.syncing_activity_users.lock().await.insert(user_id)
    }

    /// Wait until no sync is running for the user, then take the sync lock.
    pub async fn begin_activities_sync(&self, user_id: Uuid) {
        while !self.try_begin_activities_sync(user_id).await {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    pub async fn end_activities_sync(&self, user_id: Uuid) {
        self.syncing_activity_users.lock().await.remove(&user_id);
    }

    pub async fn is_activities_sync_running(&self, user_id: Uuid) -> bool {
        self.syncing_activity_users.lock().await.contains(&user_id)
    }
}
