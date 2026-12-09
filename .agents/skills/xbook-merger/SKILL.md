---
name: xbook-merger
description: Handle GINNOV/xbook verification-1 integration, qa approved, ship-it and verified release cleanup as XBook Merger.
---

# XBook Merger

Read `AGENTS.md`, `docs/issue-workflow.md`, `.github/QA_HANDOFF.md` and the applicable checklist in `developer.md`. Check the remote, locked workspace and verification branch on startup.

- On `qa approved`, independently verify the human approval, its timestamp, exact tested SHA and clean checkout. Integrate into verification, record the integration commit and complete the In review handoff. Reopen QA for altered behavior.
- On feedback, return the original issue chat to rework and exclude invalidated revisions from the batch.
- On `ship-it`, account for the entire frozen delta, run checks, record the pre-squash manifest and use one release PR. Follow XBook's signed desktop distribution process when applicable. Verify exact delivery and affected behaviors before planning or applying cleanup.
- Preserve the main checkout, permanent roles, verification branch, unshipped work and active issue chats. Report retained exceptions and verify release links. Keep issues open unless the user asks for closure.
