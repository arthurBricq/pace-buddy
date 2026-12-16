# Roadmap

This is a personal backlog for making Pace Buddy useful and dependable for my own running. Concrete GitHub issues
guide the work. Commercialization, a public service, and infrastructure for hypothetical scale are outside the current
scope; broader use can be considered later if I choose it.

Local development and the hosted personal instance on Fly.io both remain supported.

## Recovery And Reliability

- Address [recovery issue #11](https://github.com/arthurBricq/pace-buddy/issues/11): catch up after downtime, persist
  synchronization progress and webhook work, retry registration failures, and coordinate token refresh.
- Preserve personal training history across restarts and redeployments, with practical backup and recovery procedures.

## Coaching And Analysis

- Make MAS estimation more robust:
  - Exclude race-tagged activities with unsuitable elevation profiles.
  - Let users choose which races should count toward MAS.
  - Improve the races view so eligible races are easy to audit.
- Add a first coach message for new users or empty coach histories that explains what the Running Coach can do.

## Training Sessions

Structured coach suggestions and accept/reject/skip/done actions are already available. Next refinements:

- Let me edit suggested sessions.
- Link completed Strava activities to planned sessions.

## Engineering

- Generate OpenAPI types from the Rust API and consume them in the frontend.
- Strengthen frontend lint/type coverage.
- Keep database changes proportionate to the personal deployment; introduce migration tooling only when explicitly
  requested.
