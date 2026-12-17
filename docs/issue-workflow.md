# XBook issue workflow

## Project settings

| Setting | XBook value |
| --- | --- |
| Repository | GINNOV/xbook, remote `origin` |
| Integration | Issue branches → `verification-1` → one release PR to `main` |
| GitHub Projects V2 board | [xb👀k, GINNOV project 14](https://github.com/users/GINNOV/projects/14), linked from the repository Projects page. |
| Status | Todo (backlog) → Ready → In Progress → In review → Done |
| Automatic pickup | Off by default. Only enable by explicit request after verification. |
| Tracking fields | Priority, Size, Estimate, Start date, Target date |
| Review targets | A pinned CLI, private web build or installable macOS build identified by commit |
| Delivery | Signed macOS package and updater manifests on GitHub Releases. For a web deployment, confirm the destination and delivery check before shipping. |

## Start the roles

Use the active Shipper setup guide. Check for existing roles first. Keep three permanent chats with separate durable checkouts. Confirm each origin, branch and working tree, and verify that each role can find the others. Store local paths, chat IDs, private QA links and schedules outside the repository.

- **XBook - PM Manager** handles planning, filing and direct requests.
- **XBook - Automation** uses the [PM brief](../.agents/skills/xbook-pm-manager/SKILL.md) for scheduled pickup only. Creating the chat leaves pickup off.
- **XBook - Merger** verifies approvals and owns integration and release. Verify remote `verification-1` against current `main` before using it. Hold integration if it lacks the work being built on. Never advance it during setup.

Use durable independent clones or locked role worktrees. For the latter, run `node script/setup-agent-worktrees.mjs` from the primary clone after the workflow lands on main. The helper also prepares a verification checkout and a detached merge-main checkout for inspection. Keep permanent roles out of issue cleanup.

Resolve the active Shipper directory using the installed skill. Run its `scripts/shipper.py` from the intended checkout. The default branch must contain the verified [.shipper.json](../.shipper.json) before relying on verification-only integration evidence. Confirm board access and test routing on fixtures before enabling pickup.

## Triage and issue intake

1. On `setup-repo`, inventory labels across all pages, native issue types, milestones, board fields, and label references in templates, workflows and dependency tooling. Preserve the existing `area: ` spelling (for example `area: desktop`, `area: database` and `area: x-sync`). Reuse matching labels. Routing labels are `agent:agy` (#4F46E5) and `agent:codex` (#10A37F).
2. Before retiring a duplicate, enumerate open and closed issues and affected PRs, migrate every affected item, then verify the old label has no remaining uses or consumers. Keep existing labels when their replacement, issue-type support or field mapping is uncertain. Record before/after counts and migration results.
3. File only when requested. Preserve the report and add the outcome, scope, acceptance criteria, dependencies and **How to test**. Omit private paths and raw notes. Set native type (Bug, Feature or Task), milestone, assignee, canonical area and routing labels and all tracking fields. Keep tracking epics out of automatic routing. Put new work in **Todo** and verify it. A human chooses Ready.
4. Use native sub-issues for grouping and **Blocked by** links for prerequisites. Include one standalone `Shipper-Depends-On: none` for independent work or a comma-separated list such as `Shipper-Depends-On: #21, #22`. Use `pending` until links are verified. Resolve mismatches and cycles before intake.
5. For a human's direct `issue N`, PM reads the issue, discussion and PRs and runs `python3 scripts/shipper.py dependencies --repo GINNOV/xbook --issue N` using the active skill path. Require a clear result before starting or reusing its worker. Verify the In Progress move after startup.
6. For scheduled pickup, Automation reads every page and uses `python3 scripts/shipper.py route --repo GINNOV/xbook --harness codex --ready Ready` with the active skill path and normalized JSON on stdin. Use `agy` for Antigravity. Require an open Ready issue here, the signed-in account as sole assignee and exactly one routing label matching the app. Compare logins and labels case-insensitively. Require fresh `eligible` before dispatch or reuse and again before moving to **In Progress**. Read the move back.
7. Check direct and transitive prerequisites including closed issues. Hold blocked, unknown and incomplete results. If eligibility changes, pause the worker and preserve human moves. Retry on later scans, reusing the same worker. Keep unchanged holds quiet.

## QA and integration

Use [the QA handoff](../.github/QA_HANDOFF.md). Keep one issue chat from **🔨 Issue #N** through **🧪 QA #N**. For rework return to **🔧 Fixing #N** and pin a new build. Merger checks the actual human `$shipper qa-approved` in the issue chat after the tested commit. Integrate exactly that clean revision. Require fresh QA for behavior-changing conflicts.

Include a standalone `Refs #N` per issue in the integration commit. Verify reachability on verification and post a separate comment on each issue containing only `Shipper-Integration: GINNOV/xbook#N FULL_40_HEX_SHA` with the actual integration SHA. Verify the write-authorized author and comment. Skip identical latest records. Before invalidating an integration, record `pending` in place of the SHA. After rework, squash or reset, verify and record the replacement. Confirm **In review** by readback, rename to **✅ Merged #N**, close the QA task and post **How to test**. Keep the issue open.

Use Anthill design when the user requests plan review, and watch when observation is requested or a cross-issue dependency needs live coordination. Use the issue chat for routine work. If used, link the run to its exact revision.

## Release and retirement

Only Merger handles an explicit `$shipper ship-it` for the whole approved batch. Freeze the verification head and compare the entire delta with current main. Require post-commit human QA for each included change. Use one release PR with `Refs #N` references. Run the required checks on that exact head. Refresh the candidate and rerun checks if main advances. For a desktop release follow [the signing, versioning and publishing checklist](../developer.md#cutting-a-desktop-release-agent-checklist), including the matching tag, assets, updater signatures and public manifest checks. Test the shipped behavior before retirement.

Run the cleanup helper from this repository with Git, Node and authenticated GitHub CLI. Fetch current refs before recording. Use the release PR number followed by the issue numbers whose branches follow the `issue-N` convention. For example:

```sh
node script/release-cleanup.mjs record 42 17 21
node script/release-cleanup.mjs plan 42
node script/release-cleanup.mjs apply 42 <verified-delivered-full-commit-sha>
```

Record before squashing. The manifest in the common Git directory under `xbook-releases/<PR>/<head>.json` holds the PR base, reviewed head and separate local/remote tips. Recovery refs pin the recorded commits. If the release head changes, re-review and record the new snapshot. For cherry-picked work, preserve the branch until Merger proves full inclusion and records the integration evidence. The helper conservatively retires ancestry-proven branches only.

Alongside the manifest, record each issue’s chat, worktree, superseded PRs and disposable resource IDs. After delivery, link and close a superseded PR only after verifying its complete delta shipped. Archive idle shipped chats through their owning app, read back their state, and recheck attachments. For an eligible detached task workspace or a released issue checkout, verify its path, exact recorded tip, absence of untracked/ignored user data and idle state before ordinary `git worktree remove` (never force). Preserve dirty, locked, active and shared checkouts. Retire only named disposable resources after checking for remaining consumers. Keep production and shared QA. Run the helper’s plan, review retained exceptions, then apply with the verified landed revision. A retry rechecks live Git and GitHub state. Follow the active Shipper release procedure for parent reconciliation and cleanup. Verify issue links to the PR and landed commit, attach delivery evidence, confirm Done by readback and leave issues open unless closure was requested.
