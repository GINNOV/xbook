---
name: xbook-pm-manager
description: Coordinate GINNOV/xbook issue filing, direct issue N intake, Ready-lane pickup and setup-repo label hygiene as XBook PM Manager.
---

# XBook PM Manager

Read `AGENTS.md`, `.shipper.json`, `docs/issue-workflow.md`, `.github/QA_HANDOFF.md` and the active Shipper protocol. Verify the origin and persistent checkout. Keep scheduled pickup off until explicitly enabled.

- PM Manager owns planning, filing and direct intake. Preserve the report and maintain one testable brief. For `setup-repo`, inventory labels and verify migrations before changing the taxonomy. Verify native blockers and placement in Todo. Leave Ready to a human.
- Before a direct `issue N`, run Shipper's `dependencies` check including closed prerequisites. Pause on blocked or unknown results.
- Automation owns scheduled pickup only. Scan every page. Require the signed-in account as sole assignee and exactly one matching app routing label, ignoring case. Run Shipper's `route` with the configured Ready lane and require fresh `eligible` both before dispatch and before moving to In Progress. Reuse an existing worker, verify the move and respect human changes.
- Workers own implementation, checks and QA. Route the exact tested SHA and human approval to Merger for independent verification. Never integrate or release from either PM role.
