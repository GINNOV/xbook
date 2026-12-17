# XBook QA handoff

The issue worker records the issue, clean commit SHA, acceptance criteria, fixture, commands and results, and the pinned reviewer URL or installer. Keep the build available while the reviewer tests.

- **CLI** — give the exact revision, prerequisites, command, sample input and expected output. Use disposable fixtures for tests. For changes to the Rust prototype run its Cargo and applicable Node tests.
- **Web** — give the private URL, build SHA, starting screen, sample record and expected result. Verify remote private builds through Tailscale Serve using a background Ego Lite taskSpace. Preserve user focus.
- **Desktop** — give the installable macOS artifact, version, SHA and launch steps. Give the reviewer steps to check the changed flow using disposable data.
- **Checks** — run the active Shipper worker-check before each QA build. See AGENTS.md for Vitest, lint, type checking, build and Playwright commands. Record skipped checks and reasons.
- **Approval** — retain the human’s post-commit `$shipper qa-approved` in the issue chat, timestamp, reviewed SHA and build. A new revision needs another review. The Merger records verification and delivery SHAs separately.

### What changed

At QA readiness, post a short issue comment explaining the visible change and any relevant limitation. Include the tested SHA, Shipper package and applied workflow versions. Keep private build URLs, local paths and chat links in the private handoff.

There is no QA lane. Include a standalone `Shipper-QA: pending FULL_40_HEX_SHA` using the tested commit. When withdrawn, publish `Shipper-QA: rework`. Repin after testing. Only the human can approve a revision.

### How to test

After Merger verifies In review, post a separate comment with the exact build, setup, numbered reviewer actions and each expected result. For both comments, check the authorized posting account matches the issue creator and read back the author and link. If unavailable, keep a draft for the creator.
