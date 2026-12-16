# Pace Buddy

Pace Buddy is my personal training analysis and running-coach project. I use it to explore my own Strava history,
understand workouts, and get help with training decisions. It combines activity sync, interval workout parsing,
training-block reviews, and a persistent Running Coach that can use stored training context when answering.

The current focus is making the tool useful and dependable for my own training, and learning along the way. There is
no current plan to commercialize it or operate a public service. If it becomes useful enough to share more broadly,
that will be a separate decision.

Personal use can run locally or on Fly.io. Hosting and redeployment remain supported; this direction does not mean
retiring the hosted instance.

## What It Does

- Authenticates users with Strava OAuth only.
- Syncs Strava activities, laps, and streams into local SQLite storage.
- Lets runners tag activities as `normal`, `intervals`, `long_run`, or `race`.
- Parses interval-tagged workouts into work/recovery repetitions.
- Groups activities into training blocks and generates persisted AI insights.
- Provides a persistent Running Coach with automatic context, tool access, and coach memory.
- Estimates MAS (Maximum Aerobic Speed) from race-tagged activities, with user overrides.
- Tracks LLM usage cost and quota in the backend.
- Provides admin views for users, quota, invite codes, and coach-context inspection.

The old standalone generic AI chat experience has been removed. New conversational work should build on the Running
Coach.

## Repository Layout

- `backend/`: Rust workspace for the API server, domain model, storage, Strava client, LLM client, coach memory, and
  interval parsing.
- `frontend/`: React + TypeScript + Vite app.
- `doc/`: design notes and data-contract documentation.
- `.github/workflows/`: CI and manual Fly deployment workflows.

Core backend crates:

- `backend/bin`: Actix Web server, routes, static frontend serving, background tasks.
- `backend/storage`: SQLite persistence layer.
- `backend/intervals`: interval parsing algorithms.
- `backend/coach-memory`: Running Coach context, memory, classifier, and normalizer.
- `backend/llm`: OpenRouter client abstraction.
- `backend/strava-client`: Strava API client and DTO conversions.
- `backend/domain`: shared domain models and errors.

## Documentation

- [AI coach data inputs](doc/ai-coach-data-inputs.md): what the Running Coach can see automatically and through tools.
- [Strava sync recovery](doc/strava-sync-recovery.md): webhook queue, checkpointed reconciliation, status, and
  backup/restore for the hosted instance.
- [Interval model](doc/interval-model.md): design notes for interval parsing and workout modeling.
- [Coach suggested sessions plan](doc/coach-suggested-sessions-plan.md): planning notes for coach-driven session
  suggestions.
- [Data and provider notes](COMPLIANCE.md): constraints around Strava data, AI usage, retention, and deletion.
- [Roadmap](ROADMAP.md): fixes and improvements for the personal training workflow.
- [Security policy](SECURITY.md): how to handle vulnerabilities, secrets, and private athlete data.

## Local Development

### Prerequisites

- Rust toolchain, stable channel.
- Node.js 22+ and npm.
- A Strava API application for local development.
- Optional: an OpenRouter API key for AI features.

Copy the example environment file and fill in local values:

```bash
cp .env.example .env
```

The backend reads configuration from environment variables. It also supports local files named
`backend/strava_client_id`, `backend/strava_client_secret`, and `backend/openrouter_key`; these files are ignored by
Git.

### Backend

From `backend/`:

```bash
cargo run
```

Useful local variables:

- `DATABASE_URL=sqlite:data.db?mode=rwc`
- `BASE_URL=http://localhost:5173`
- `STRAVA_REDIRECT_URI=http://localhost:5173/api/strava/callback`
- `FRONTEND_URL=http://localhost:5173`
- `ADMIN_STRAVA_ID=<your-strava-athlete-id>`

`OPENROUTER_API_KEY` is optional. When it is missing, LLM-powered features are disabled.

### Frontend

From `frontend/`:

```bash
npm install
npm run dev
```

The Vite dev server proxies `/api` to `http://localhost:8080`.

## Checks

Backend:

```bash
cd backend
cargo test
cargo clippy --all-features --all-targets --workspace
```

Frontend:

```bash
cd frontend
npm test
npm run lint
```

## Configuration

Main backend environment variables:

- `DATABASE_URL` (default: `sqlite:data.db?mode=rwc`)
- `JWT_SECRET` (required outside local development)
- `STRAVA_CLIENT_ID`
- `STRAVA_CLIENT_SECRET`
- `STRAVA_REDIRECT_URI`
- `FRONTEND_URL`
- `BASE_URL`
- `OPENROUTER_API_KEY`
- `STRAVA_WEBHOOK_VERIFY_TOKEN`
- `STRAVA_WEBHOOK_REPLACE_EXISTING` (default `false`; see [sync recovery](doc/strava-sync-recovery.md#webhook-subscription))
- `ADMIN_STRAVA_ID`
- `QUOTA_MARKUP_RATIO`
- `HOST`
- `PORT`

Use `.env.example` as the source of truth for local variable names and expected formats.

## Personal Deployment

The repository includes a Dockerfile and a manual Fly.io deployment workflow for the hosted personal instance.

Hosted secrets should be set through the deployment platform, not committed to Git:

```bash
fly secrets set JWT_SECRET=...
fly secrets set STRAVA_CLIENT_ID=...
fly secrets set STRAVA_CLIENT_SECRET=...
fly secrets set STRAVA_WEBHOOK_VERIFY_TOKEN=...
fly secrets set OPENROUTER_API_KEY=...
fly secrets set ADMIN_STRAVA_ID=...
```

The Fly workflow is manual (`workflow_dispatch`) and uses `FLY_API_TOKEN` from GitHub Actions secrets.

## Current Priorities

Work is guided by concrete issues and my own use of the app:

- Recover reliably after downtime, restarts, and redeployments without losing training history or requiring a full
  refresh: [recovery issue #11](https://github.com/arthurBricq/pace-buddy/issues/11).
- Improve the accuracy and usefulness of workout analysis and the Running Coach.
- Keep the app easy to maintain, with changes sized to the personal workflow.

Privacy, credentials, and provider constraints still matter for personal use; see `SECURITY.md` and `COMPLIANCE.md`.
Public-service and commercial plans are deferred rather than assumed prerequisites for routine development.

## License

No open-source license has been selected yet. Until a license is added, default copyright restrictions apply.
