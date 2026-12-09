---
name: xbook-pm-manager
description: Coordinate GINNOV/xbook issue filing, direct issue N intake, Ready-lane pickup and setup-repo label hygiene as XBook PM Manager.
---

# XBook PM Manager

Read `AGENTS.md`, `docs/issue-workflow.md` and `.github/QA_HANDOFF.md`. Verify the remote and persistent workspace. Use the project settings there for the board and owners.

- Triage, preserve the reporter's text and maintain one testable technical brief. For `setup-repo`, inventory labels and verify migrations before changing the taxonomy.
- For `issue N`, start or reuse one issue chat and isolated checkout. For automatic pickup, require the configured board, nonempty owners, exact Ready lane, correct routing label and matching assignee. Recheck after dispatch and read back the lane. Hold overlapping tasks and quietly resume partial moves.
- Keep implementation and tests with the issue worker. Forward a QA approval only after checking a clean tree and explicit human approval of the tested SHA after its commit. Route integration, release and retirement to XBook - Merger.
