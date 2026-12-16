# Security Policy

Pace Buddy is a personal running project that can run locally or on Fly.io. It handles private athlete data, OAuth
credentials, Strava tokens, and LLM prompts. Protect that data and treat security and privacy issues as sensitive in
both environments.

## Reporting

Do not open a public issue for vulnerabilities, leaked secrets, private athlete data, or token exposure. Use GitHub
private vulnerability reporting if it is enabled for the repository, or contact the maintainer through a private channel.

## Secrets

Never commit:

- Strava client secrets.
- Strava access or refresh tokens.
- OpenRouter API keys.
- JWT signing secrets.
- Fly API tokens.
- Local SQLite databases, recovered production databases, or exported athlete data.

Use `.env.example` for variable names and deployment secret stores for hosted values.

## Local Data

SQLite databases are ignored by Git, but they can still contain sensitive Strava data. Remove local database files and
recovered backups before sharing archives, screenshots, or workspace snapshots.

## Personal Deployment

Keep credential handling, backups, recovery, and deletion behavior appropriate for the personal instance. Review
`COMPLIANCE.md` for provider constraints, check the rotation status of any previously exposed secrets, and verify
disconnect, deauthorization, and activity deletion flows end to end as the relevant issues are addressed.

Supporting a hosted personal instance does not imply a commercial or public-service roadmap.
