# Data And Provider Notes

Pace Buddy is a personal running and learning project, with no current plan to commercialize it or operate a public
service. These notes record data-handling and provider constraints relevant to that personal workflow, whether it runs
locally or on Fly.io. Any expansion beyond personal use is a separate decision.

Personal scope does not establish an exemption from provider terms. Keep factual constraints documented and track
concrete engineering work in issues alongside the rest of the personal backlog.

Sources reviewed on June 30, 2026:

- https://www.strava.com/legal/api
- https://www.strava.com/legal/api_policy

## Strava Data And AI

Pace Buddy uses Strava-derived activity data to build prompts and tool results for LLM-powered coaching and training
insights. As of the June 1, 2026 policy version reviewed during the June cleanup, the policy contains explicit
restrictions on using Strava API data in AI applications, including model input, grounding, context windows,
embeddings, prompts, training, and fine-tuning.

These notes do not establish permission for the existing AI integration. Options to resolve the data-use question
include obtaining explicit permission, changing the data source or feature design, or using only user-provided
non-Strava context for LLM features. Keep this constraint visible without treating the project as a commercial-launch
roadmap.

## Data Use Intent

The app is designed around the maintainer's own running history, training decisions, and learning. It does not provide
a social feed, leaderboard, public athlete comparison, or Strava-like network features.

Strava data is used for:

- OAuth login and account linking.
- Activity list and activity detail views.
- Workout tagging.
- Interval parsing and workout review.
- Training-block summaries.
- MAS estimation from race-tagged activities.
- Running Coach context and coach tools, subject to the provider constraint above.

## Retention And Deletion

The app caches synced Strava data in SQLite to avoid unnecessary API calls and to power analysis features.

Retention and deletion behavior belong in the engineering backlog for personal use too. The June 1, 2026 API Policy
reviewed during the June cleanup recorded these requirements:

- Cached Strava data must not be retained longer than seven days unless the applicable terms allow it.
- Activity deletion events must be reflected within forty-eight hours.
- Deauthorization or user deletion requests must remove Strava data and derived personal data expeditiously, with a
  thirty-day outer limit unless a valid legal basis requires longer retention.
- Deauthorization should revoke the token and delete user data held by the app.
- User disconnect/delete flows should remove Strava tokens and derived user data.
- Stream and lap caching should be audited separately because streams can contain sensitive activity traces.

## AI And Third-Party Providers

The LLM provider currently receives prompt context assembled by the backend. That context can include Strava-derived
training summaries and, through coach tools, detailed session descriptions.

For the personal AI workflow:

- Confirm whether this usage is permitted by Strava's current terms.
- Confirm the LLM provider's data-use and retention settings.
- Avoid sending raw access tokens, refresh tokens, email addresses, or unrelated profile data to any LLM provider.
- Keep `doc/ai-coach-data-inputs.md` current whenever coach context or coach tool payloads change.

## Secrets

Do not commit credentials or deployment secrets. The following must live in environment variables, local ignored files,
or deployment secret stores:

- `JWT_SECRET`
- `STRAVA_CLIENT_ID`
- `STRAVA_CLIENT_SECRET`
- `STRAVA_WEBHOOK_VERIFY_TOKEN`
- `OPENROUTER_API_KEY`
- `ADMIN_STRAVA_ID`

Review the rotation status of the Strava webhook verification token previously committed in `fly.toml`; personal use
does not make an exposed credential safe.

## Practical Follow-Up

Track recovery, missed deletion/deauthorization, and cleanup of affected derived data in
[recovery issue #11](https://github.com/arthurBricq/pace-buddy/issues/11). Keep credentials in local ignored files or the
hosting secret store, and keep personal databases and backups out of shared archives.

If the maintainer later chooses to serve other people, revisit provider permission, consent and privacy documentation,
support, and licensing for that new scope.
