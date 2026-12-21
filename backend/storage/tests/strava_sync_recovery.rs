//! Storage guarantees relied on by Strava recovery after downtime: the
//! durable webhook queue, the reconciliation checkpoint, and preservation of
//! local identity and tags across re-synchronization.

use chrono::{DateTime, Duration, Utc};
use domain::{Activity, ActivityTag, StravaToken, StravaWebhookBacklog, StravaWebhookEvent, User};
use storage::{SqliteStorage, Storage};
use uuid::Uuid;

struct TestDb {
    db: SqliteStorage,
    path: String,
}

impl Drop for TestDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path));
        }
    }
}

async fn open_db() -> TestDb {
    let path = std::env::temp_dir()
        .join(format!("strava_sync_test_{}.db", Uuid::new_v4().simple()))
        .to_string_lossy()
        .into_owned();
    let db = SqliteStorage::new(&format!("sqlite:{path}?mode=rwc"))
        .await
        .expect("open storage");
    TestDb { db, path }
}

async fn create_user(db: &SqliteStorage, name: &str) -> User {
    let user = User::new(name.into(), name.into(), None);
    db.create_user(&user).await.expect("create user");
    user
}

fn event(object_id: i64, aspect_type: &str, event_time: i64) -> StravaWebhookEvent {
    StravaWebhookEvent {
        object_type: "activity".into(),
        object_id,
        aspect_type: aspect_type.into(),
        owner_id: 42,
        event_time,
        updates_json: "{}".into(),
    }
}

fn activity(user_id: Uuid, strava_id: i64, start_date: DateTime<Utc>) -> Activity {
    Activity {
        id: Uuid::new_v4(),
        user_id,
        strava_id,
        name: format!("Run {strava_id}"),
        sport_type: "Run".into(),
        start_date,
        elapsed_time: 3600,
        moving_time: 3500,
        distance: 10_000.0,
        total_elevation_gain: 50.0,
        average_speed: 2.8,
        max_speed: 4.0,
        average_heartrate: None,
        max_heartrate: None,
        average_cadence: None,
        average_watts: None,
        calories: None,
        tag: ActivityTag::Normal,
        summary_polyline: None,
        workout_type: None,
        streams_fetched_at: None,
        created_at: Utc::now(),
    }
}

#[tokio::test]
async fn webhook_events_are_deduplicated_and_processed_in_order() {
    let t = open_db().await;
    let db = &t.db;

    assert!(db
        .enqueue_strava_webhook_event(&event(1, "create", 100))
        .await
        .unwrap());
    assert!(db
        .enqueue_strava_webhook_event(&event(2, "create", 101))
        .await
        .unwrap());
    // Strava redelivery of the same event.
    assert!(!db
        .enqueue_strava_webhook_event(&event(1, "create", 100))
        .await
        .unwrap());
    // Same activity, different event: kept.
    assert!(db
        .enqueue_strava_webhook_event(&event(1, "update", 102))
        .await
        .unwrap());

    assert_eq!(
        db.get_strava_webhook_backlog(42).await.unwrap(),
        StravaWebhookBacklog {
            pending: 3,
            failed: 0
        }
    );

    let first = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .expect("an event is due");
    assert_eq!(first.event, event(1, "create", 100));
    assert_eq!(first.attempts, 0);

    db.complete_strava_webhook_event(first.id).await.unwrap();
    let second = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.event, event(2, "create", 101));
}

#[tokio::test]
async fn failed_webhook_events_are_retried_later_then_marked_failed() {
    let t = open_db().await;
    let db = &t.db;

    db.enqueue_strava_webhook_event(&event(1, "create", 100))
        .await
        .unwrap();
    let queued = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .unwrap();

    let retry_at = Utc::now() + Duration::minutes(5);
    db.fail_strava_webhook_event_attempt(queued.id, "Strava rate limited", Some(retry_at))
        .await
        .unwrap();

    // Not due before the retry time, still pending (survives a restart).
    assert!(db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .is_none());
    assert_eq!(db.get_strava_webhook_backlog(42).await.unwrap().pending, 1);

    let retried = db
        .next_due_strava_webhook_event(retry_at + Duration::seconds(1))
        .await
        .unwrap()
        .expect("due after retry time");
    assert_eq!(retried.attempts, 1);

    db.fail_strava_webhook_event_attempt(retried.id, "still failing", None)
        .await
        .unwrap();
    assert!(db
        .next_due_strava_webhook_event(Utc::now() + Duration::days(1))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        db.get_strava_webhook_backlog(42).await.unwrap(),
        StravaWebhookBacklog {
            pending: 0,
            failed: 1
        }
    );
}

#[tokio::test]
async fn completed_webhook_events_are_purged_but_failed_ones_are_kept() {
    let t = open_db().await;
    let db = &t.db;

    db.enqueue_strava_webhook_event(&event(1, "create", 100))
        .await
        .unwrap();
    db.enqueue_strava_webhook_event(&event(2, "create", 101))
        .await
        .unwrap();
    let a = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .unwrap();
    db.complete_strava_webhook_event(a.id).await.unwrap();
    let b = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .unwrap();
    db.fail_strava_webhook_event_attempt(b.id, "boom", None)
        .await
        .unwrap();

    let purged = db
        .purge_completed_strava_webhook_events(Utc::now() + Duration::seconds(1))
        .await
        .unwrap();
    assert_eq!(purged, 1);
    assert_eq!(db.get_strava_webhook_backlog(42).await.unwrap().failed, 1);
}

#[tokio::test]
async fn sync_checkpoint_only_moves_forward_and_failures_do_not_touch_it() {
    let t = open_db().await;
    let db = &t.db;
    let user = create_user(db, "checkpoint").await;

    assert!(db.get_strava_sync_state(user.id).await.unwrap().is_none());

    let t1 = Utc::now() - Duration::days(2);
    let t0 = t1 - Duration::days(5);

    db.record_strava_sync_success(user.id, t1).await.unwrap();
    // A run that started earlier but finished later must not move it back.
    db.record_strava_sync_success(user.id, t0).await.unwrap();
    let state = db.get_strava_sync_state(user.id).await.unwrap().unwrap();
    assert_eq!(state.reconciled_until.unwrap().timestamp(), t1.timestamp());
    assert!(state.last_error.is_none());

    db.record_strava_sync_failure(user.id, "Strava rate limited")
        .await
        .unwrap();
    let state = db.get_strava_sync_state(user.id).await.unwrap().unwrap();
    assert_eq!(state.reconciled_until.unwrap().timestamp(), t1.timestamp());
    assert_eq!(state.last_error.as_deref(), Some("Strava rate limited"));
    assert!(state.last_error_at.is_some());

    db.record_strava_sync_success(user.id, Utc::now())
        .await
        .unwrap();
    let state = db.get_strava_sync_state(user.id).await.unwrap().unwrap();
    assert!(state.reconciled_until.unwrap() > t1);
    assert!(state.last_error.is_none());
}

#[tokio::test]
async fn failure_before_any_success_has_no_checkpoint() {
    let t = open_db().await;
    let db = &t.db;
    let user = create_user(db, "nocheckpoint").await;

    db.record_strava_sync_failure(user.id, "network down")
        .await
        .unwrap();
    let state = db.get_strava_sync_state(user.id).await.unwrap().unwrap();
    assert!(state.reconciled_until.is_none());
    assert!(state.last_success_at.is_none());
}

#[tokio::test]
async fn resync_preserves_local_id_and_tag_and_refs_respect_the_window() {
    let t = open_db().await;
    let db = &t.db;
    let user = create_user(db, "refs").await;

    let now = Utc::now();
    let old = activity(user.id, 1, now - Duration::days(40));
    let recent = activity(user.id, 2, now - Duration::days(3));
    db.upsert_activities(&[old.clone(), recent.clone()])
        .await
        .unwrap();
    db.update_activity_tag(recent.id, user.id, ActivityTag::Intervals)
        .await
        .unwrap();

    // Re-sync of the same Strava activity (fresh in-memory UUID, default tag).
    let mut resynced = activity(user.id, 2, now - Duration::days(3));
    resynced.name = "Renamed on Strava".into();
    db.upsert_activities(&[resynced]).await.unwrap();

    let stored = db.get_activity_by_strava_id(2, user.id).await.unwrap();
    assert_eq!(stored.id, recent.id);
    assert_eq!(stored.tag, ActivityTag::Intervals);
    assert_eq!(stored.name, "Renamed on Strava");

    let window: Vec<i64> = db
        .list_activity_strava_refs(user.id, Some(now - Duration::days(30)), None)
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(window, vec![2]);

    let all = db
        .list_activity_strava_refs(user.id, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);

    let before: Vec<i64> = db
        .list_activity_strava_refs(user.id, None, Some(now - Duration::days(30)))
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(before, vec![1]);

    db.delete_activity_by_strava_id(1, user.id).await.unwrap();
    assert!(db.get_activity_by_strava_id(1, user.id).await.is_err());
    assert!(db.get_activity_by_strava_id(2, user.id).await.is_ok());
}

#[tokio::test]
async fn disconnect_clears_checkpoint_so_relink_reimports() {
    let t = open_db().await;
    let db = &t.db;
    let user = create_user(db, "disconnect").await;

    db.upsert_strava_token(&StravaToken {
        user_id: user.id,
        strava_athlete_id: 42,
        access_token: "a".into(),
        refresh_token: "r".into(),
        expires_at: Utc::now() + Duration::hours(1),
    })
    .await
    .unwrap();
    db.upsert_activities(&[activity(user.id, 1, Utc::now())])
        .await
        .unwrap();
    db.record_strava_sync_success(user.id, Utc::now())
        .await
        .unwrap();

    db.delete_strava_data(user.id).await.unwrap();

    assert!(db.get_strava_sync_state(user.id).await.unwrap().is_none());
    assert!(db
        .list_activity_strava_refs(user.id, None, None)
        .await
        .unwrap()
        .is_empty());
    // The account itself is preserved.
    assert!(db.get_user_by_id(user.id).await.is_ok());
}

#[tokio::test]
async fn failed_webhook_events_can_be_requeued_for_their_athlete_only() {
    let t = open_db().await;
    let db = &t.db;

    db.enqueue_strava_webhook_event(&event(1, "update", 100))
        .await
        .unwrap();
    let mut other = event(2, "update", 101);
    other.owner_id = 7;
    db.enqueue_strava_webhook_event(&other).await.unwrap();

    // Exhaust both events.
    for _ in 0..2 {
        let q = db
            .next_due_strava_webhook_event(Utc::now())
            .await
            .unwrap()
            .unwrap();
        db.fail_strava_webhook_event_attempt(q.id, "Strava 503", None)
            .await
            .unwrap();
    }
    assert_eq!(db.get_strava_webhook_backlog(42).await.unwrap().failed, 1);

    assert_eq!(
        db.requeue_failed_strava_webhook_events(42).await.unwrap(),
        1
    );

    let requeued = db
        .next_due_strava_webhook_event(Utc::now())
        .await
        .unwrap()
        .expect("requeued event is due");
    assert_eq!(requeued.event, event(1, "update", 100));
    // The attempt count is kept, so the worker gives it one more try only.
    assert_eq!(requeued.attempts, 1);
    assert_eq!(
        db.get_strava_webhook_backlog(42).await.unwrap(),
        StravaWebhookBacklog {
            pending: 1,
            failed: 0
        }
    );
    // The other athlete's failed event is untouched.
    assert_eq!(db.get_strava_webhook_backlog(7).await.unwrap().failed, 1);
}
