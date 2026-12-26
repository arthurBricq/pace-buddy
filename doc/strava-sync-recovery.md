# Strava Sync Recovery

How Pace Buddy keeps its Strava copy correct across downtime, restarts, and redeployments, and what to do when
something looks wrong. Tracks [issue #11](https://github.com/arthurBricq/pace-buddy/issues/11).

## How data stays in sync

Two mechanisms work together. Webhooks keep updates fast; reconciliation guarantees correctness.

### 1. Durable webhook queue

`POST /api/strava/webhook` stores the event in the `strava_webhook_events` table **before** answering 200. If storing
fails, Strava gets a 500 and redelivers. Strava redeliveries are deduplicated on
`(object_type, object_id, aspect_type, owner_id, event_time)`.

A single background worker processes due events in order:

- `activity create/update`: fetch the activity from Strava and upsert it. A 404 means the activity is gone or no
  longer visible, so it is deleted locally.
- `activity delete`: delete the activity and its streams, laps, and interval results.
- `athlete update` with `authorized=false`: delete the athlete's Strava data, token, and sync checkpoint. The account
  itself is kept.

Each event re-reads the current state from Strava, so duplicate and out-of-order events are harmless. Failures
(including Strava 429/5xx) are retried with exponential backoff (1, 2, 4 … 128 minutes, 8 attempts). Pending events
survive restarts. Events that exhaust their retries are marked `failed`. After every successful reconciliation of
that athlete they get one more attempt. This covers updates to activities older than the reconciliation overlap.
Completed events are purged after 14 days.

### 2. Checkpointed reconciliation

Each linked athlete has a row in `strava_sync_state`. `reconciled_until` means that every activity which started
before this instant has been checked against Strava. It is independent of stored activity dates, so a webhook for a new
activity never hides a gap.

A reconciliation run:

1. Records its start time `T`.
2. Lists Strava activities that started after `reconciled_until - 30 days` (or the full history when there is no
   checkpoint yet).
3. Upserts all of them. Local UUIDs, tags, training blocks, and derived data of existing rows are preserved.
4. For each stored activity in that window that Strava did not list, asks Strava for that activity individually and
   deletes it locally **only** on a 404. A shifted page therefore never deletes data.
5. Only after every write succeeded, advances `reconciled_until` to `T`. A failure records `last_error` and leaves the
   checkpoint untouched, so the next run redoes the same window. Every step is idempotent.

The 30-day overlap catches activities uploaded late with an older start date, as well as edits and deletions whose
webhook was missed.

Reconciliation runs:

- 30 seconds after startup, then every 6 hours, for every linked athlete.
- Every 15 minutes for athletes whose latest sync failed, for example because of Strava's rate limit.
- On every Strava login or link: a full import for a new account, an incremental catch-up otherwise.
- From **Profile → Request Strava Resync** (`POST /api/activities/sync` with no body window).

A bounded repair of an older window is available with `POST /api/activities/sync` and
`{"after": <epoch>, "before": <epoch>}`. It upserts and reconciles deletions within that window without moving the
checkpoint.

Only one sync runs per user at a time. Activity webhooks, deauthorization and Disconnect take the same per-user lock,
so a sync that listed an activity can never write it back after a deletion or a disconnect. Token refreshes are serialized and re-read the persisted token, so concurrent
callers never race on Strava's rotated refresh token.

### Webhook subscription

Strava allows one webhook subscription per application. When `BASE_URL` and `STRAVA_WEBHOOK_VERIFY_TOKEN` are set, the
server checks the subscription 5 seconds after startup and then every 12 hours. Failures are retried with backoff
(1 minute, doubling, capped at 1 hour).

If the application's subscription points at a **different** callback, it is left in place and an error is logged.
Set `STRAVA_WEBHOOK_REPLACE_EXISTING=true` only on the instance that should own the subscription, for example after
changing the hosted domain. Local callbacks (`localhost`, `127.0.0.1`) never manage the subscription. Prefer a
separate Strava API application for local development.

## Checking status

`GET /api/activities/sync/status` (also shown on the Profile page) returns:

- `status`: `running`, `finished`, `failed` (the latest attempt failed after the last success), or `idle`.
- `last_success_at`, `reconciled_until`, `last_error_at`, and `error`.
- `webhook_backlog`: `{ pending, failed }` event counts for the athlete.

No credentials are included.

Useful log lines (`fly logs`): `Reconciled user`, `Reconciliation failed`, `Webhook event ... failed on attempt`,
`Strava webhook subscription verified`.

## After downtime

Nothing is needed. Start or redeploy the app. Pending webhook events are processed immediately, and the startup
reconciliation catches up on everything missed (new, edited, and deleted activities) from each athlete's checkpoint.

If an athlete revoked access while the server was down, Strava API calls for that athlete fail with an authorization
error. The failure shows up in the sync status. The data is **not** deleted automatically on an API error, to avoid
destroying training history because of a transient problem. Remove it with **Disconnect** on the Profile page.

## Troubleshooting

- **Activities missing after a long outage**: check the sync status. If it failed (for example after Strava rate
  limiting), wait for the next retry (within 15 minutes) or press **Request Strava Resync**.
- **Something older than 30 days before the checkpoint looks wrong**: run a bounded repair with an explicit
  `after`/`before` window.
- **Force a full re-check of one athlete**: delete their checkpoint row
  (`DELETE FROM strava_sync_state WHERE user_id = '...'`). The next run reconciles the full history. Tags and IDs are
  preserved.
- **No webhooks arriving**: look for subscription errors in the logs, and check whether another callback owns the
  application's subscription.

## Backup and restore (Fly.io)

The SQLite database lives on the Fly volume `data`, mounted at `/data` (`DATABASE_URL=sqlite:/data/data.db`).

Fly takes daily snapshots of volumes. Before risky operations, take an extra one manually:

```bash
fly volumes list                         # find the volume id
fly volumes snapshots create <volume-id> # on-demand snapshot
fly volumes snapshots list <volume-id>
```

To restore, create a volume from a snapshot and attach it in place of the current one:

```bash
fly volumes create data --snapshot-id <snapshot-id> --region fra
# then destroy or detach the old volume so the machine mounts the restored one
```

After a restore, the database is older than Strava. Start the app normally: the restored checkpoints are older too, so
reconciliation automatically re-fetches everything since the snapshot, including deletions. Pending webhook events in
the restored database are replayed harmlessly.

For an off-platform copy, download the database files with `fly ssh sftp get`. The database uses SQLite's WAL mode,
so copy `data.db` together with `data.db-wal` and `data.db-shm`. A snapshot is the more reliable option while the app
is running.

Never use `--fresh-start` or the admin "delete all data" action on the hosted instance; they wipe the database.
