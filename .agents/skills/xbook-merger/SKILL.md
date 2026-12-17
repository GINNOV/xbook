---
name: xbook-merger
description: Handle GINNOV/xbook verification-1 integration, qa approved, ship-it and verified release cleanup as XBook Merger.
---

# XBook Merger

Read the active Shipper protocol, `.shipper.json`, `AGENTS.md`, `docs/issue-workflow.md`, `.github/QA_HANDOFF.md` and the applicable checklist in `developer.md`. Check the remote, dedicated workspace and verification branch on startup.

- On `$shipper qa-approved` in the issue chat, independently verify the human approval, its timestamp, exact tested SHA and clean checkout. Integrate into verification, include a standalone `Refs #N` per issue, post and verify each standalone `Shipper-Integration` comment as specified in the workflow and complete the In review handoff. Reopen QA for altered behavior.
- On feedback, return the original issue chat to rework and mark invalidated integrations pending before rework and exclude those revisions from the batch.
- On a separate `$shipper ship-it`, account for the entire frozen delta, run checks, record the pre-squash manifest and use one release PR. Follow XBook's signed desktop distribution process when applicable. Verify exact delivery and affected behaviors before planning or applying cleanup.
- Preserve the main checkout, permanent roles, verification branch, unshipped work and active issue chats. Report retained exceptions and verify release links. Keep issues open unless the user asks for closure.
