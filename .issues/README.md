# Issues

Local issue queue for OpenCode sessions.

## Convention

- One file per issue: `NNNN-short-title.md`.
- Start each file with `Status: open|in-progress|blocked|done` and `Updated: YYYY-MM-DD`.
- Keep scope, acceptance checklist, and notes in the issue file.
- Update the issue status when work starts or finishes.

## Order

1. Freeze API, protocol, and packet format before implementation.
2. Scaffold native core against frozen contracts.
3. Add Linux and Android platform adapters.
4. Add election/failover and audio-path tests.
