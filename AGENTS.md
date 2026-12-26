I am the main developer of this application. I am a self-trained runner, and I use data science and LLMs to improve my
running performance and get better help with training decisions.

This is a personal project built for my own running and learning. The current aim is to make it useful and dependable
for me and for close friends, with no current plan to commercialize it or operate a public service. If it becomes useful to others later,
I will decide on that direction separately.

# Project Direction

Prioritize my own training workflow, concrete bugs, data integrity, reliable recovery, and low maintenance. Track
actionable findings in GitHub issues and prefer focused, incremental fixes. Keep engineering proportionate to actual
needs; public-launch preparation, growth, monetization, and infrastructure for hypothetical scale are outside the
current roadmap.

Fly.io remains a supported way to run my personal instance. Personal use includes hosted use, not just local
development. Keep deployment and redeployment support available; changing project scope does not request a shutdown.

The primary product experience is the **Running Coach**: a persistent, contextual AI coach that understands the user's
Strava history, profile, goals, training context, and prior coaching conversation.

The old standalone "AI chat" feature has been removed. Do not reintroduce generic chats, chat lists, chat-from-insight
flows, or manual "add context to chat" panels unless the user explicitly asks for that feature again. New conversational
work should build on the Running Coach.

# Tracking Work

Work is tracked on the [PaceBuddy Board](https://github.com/users/arthurBricq/projects/1).

- **Main issues** ("Main issue: ...") describe one direction each. They are goals, not tasks: never implement one
  directly. Read the parent main issue for context before starting a sub-issue.
- New issues belong under the main issue they serve, as a sub-issue.
- The board's `Status` is the only record of an issue's stage: Idea → Shaping → Ready → In progress → Review → Done.
- Only start an issue on your own initiative when it is `Ready`; take the highest `Priority` first. In `Idea` and
  `Shaping`, help with questions or prototypes, but leave the decision to me. A direct request from me always counts.
- Move the issue to `In progress` when you start, and to `Review` when the pull request is open.
- A pull request shows evidence that the change works (screenshots, example conversations, or test results) and lists
  the design choices that deserve a review. Point out changes to login, data deletion, the database, or Strava sync.
- I merge and deploy, unless I explicitly ask you to.

# Features

## Running Coach

The Running Coach is the main AI feature. It should stay automatically contextualized from the user's stored Strava data,
runner profile, optional goals, recent activities, quality sessions, and coach memory.

The coach has tool access so it can query user data from the database when answering. Prefer improving this coach over
adding separate LLM conversation surfaces.

The AI-coach data input contract is documented in [`doc/ai-coach-data-inputs.md`](doc/ai-coach-data-inputs.md). Update
that document when changing the automatic coach context, coach tool payloads, or detailed session description format.

## Interval Parsing Algorithm

One of the core values of the project is the **interval parsing algorithm** in `backend/intervals/src/lib.rs`.

Every activity tagged as `intervals` can be parsed into a series of intervals, which gives high descriptive value for
workout review, training summaries, and coaching context.

## Trainings and AI Insights

Users can create training programs / training blocks that group sessions over a time window. The app derives quality
sessions from the training range and can generate AI insights for that training, such as critical overviews or interval
suggestions.

Training insights are persisted for review. They are not converted into standalone chats anymore.

# Technical Details

- Backend: Rust workspace, with the main server in `backend/bin/src/main.rs` and route wiring in
  `backend/bin/src/routes/mod.rs`.
- Frontend: React + TypeScript compiled with Vite.
- Storage: SQLite, initialized directly at startup without a migration framework.
- Data source: Strava API. Synced Strava data is cached in SQLite to avoid unnecessary API calls.
- Protect private athlete data and credentials in both local and hosted use. Keep data retention, deletion, webhook
  behavior, and API usage in view; provider constraints are documented in `COMPLIANCE.md`. Personal scope does not
  establish an exemption from provider terms.
- Authentication and account linking use Strava OAuth only; there is no local password or passkey flow.
- LLM model listing and model cost tiers are shared infrastructure under `/api/llm/*`, not a chat feature.

# Development Mode

This project is under active development. For database changes, a disposable local development database can be dropped
and rebuilt from scratch. Preserve my personal training history and the hosted database unless I explicitly request a
reset. Do not add migration machinery unless I explicitly ask for it.
