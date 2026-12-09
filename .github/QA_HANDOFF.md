# XBook QA handoff

The issue worker records the issue, clean commit SHA, acceptance criteria, fixture, commands and results, and the pinned reviewer URL or installer. Keep the build available while the reviewer tests.

- **Web** — give the private URL, build SHA, starting screen, sample record and expected result. Open that URL from the reviewer's access path.
- **Desktop** — give the installable macOS artifact, version, SHA and launch steps. Open the artifact and check the changed flow using disposable data.
- **Checks** — see AGENTS.md for Vitest, lint, type checking, build and Playwright commands. Record skipped checks and reasons.
- **Approval** — retain the human’s post-commit `qa approved`, timestamp, reviewed SHA and build. A new revision needs another review. The Merger records verification and delivery SHAs separately.

### What changed

At QA readiness, post a short issue comment explaining the visible change and any relevant limitation. Link the pinned build.

### How to test

After Merger verifies In review, post a separate comment with the exact build, setup, numbered reviewer actions and each expected result. For both comments, check the authorized posting account matches the issue creator and read back the author and link. If unavailable, keep a draft for the creator.
