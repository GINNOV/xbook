# XBook issue workflow

## Project settings

| Setting | XBook value |
| --- | --- |
| Repository | GINNOV/xbook, remote `origin` |
| Integration | Issue branches → `verification-1` → one release PR to `main` |
| GitHub Projects V2 board | [xb👀k, GINNOV project 14](https://github.com/users/GINNOV/projects/14), linked from the repository Projects page. |
| Automatic intake owners | Empty. Automatic intake is disabled. A direct `issue N` instruction starts one issue. |
| Status options | Backlog, Ready, In progress, In review, Done |
| Tracking fields | Priority, Size, Estimate, Start date, Target date |
| Review targets | A private, SHA-pinned web build or an installable macOS build identified by version and SHA |
| Delivery | Signed macOS package and updater manifests on GitHub Releases. For a web deployment, confirm the destination and delivery check before shipping. |

## Start the roles

Give one persistent **XBook - PM Manager** chat the PM Manager role and one **XBook - Merger** chat the Merger role. Find existing chats by repository and role before creating or pinning them. Attach each to its corresponding locked checkout. Run `git remote get-url origin`, `git worktree list --porcelain`, and `git status --short --branch` from each. Merger also checks `git rev-parse --verify verification-1`. Record chat IDs and reviewer URLs locally.

From a normal primary clone, run `node script/setup-agent-worktrees.mjs` to create the four locked checkouts. It fetches main and an existing remote verification branch, reuses local branches, and checks existing attachments. PM Manager, Merger and merge-main use detached checkouts. Use merge-main for inspection only.

## Triage and issue intake

1. On `setup-repo`, inventory labels across all pages, native issue types, milestones, board fields, and label references in templates, workflows and dependency tooling. Preserve the existing `area: ` spelling (for example `area: desktop`, `area: database` and `area: x-sync`). Reuse matching labels. Routing labels are `agent:agy` (#4F46E5) and `agent:codex` (#10A37F).
2. Before retiring a duplicate, enumerate open and closed issues and affected PRs, migrate every affected item, then verify the old label has no remaining uses or consumers. Keep existing labels when their replacement, issue-type support or field mapping is uncertain. Record before/after counts and migration results.
3. For a new issue, preserve the original report. Add a concise technical brief with agreed scope, acceptance criteria, dependencies and verification. Record the native type (Bug, Feature or Task), milestone, assignee, filing tool’s routing label, appropriate area labels and project fields. Use agreed decisions in design notes as input to scoping. Keep open questions visible.
4. For direct `issue N`, fetch the issue, discussion and linked PRs. Reuse an active issue chat or create **🔨 Issue #N** with checkout `issue-N`. Once active, move its card to In progress and verify the move if the project board is configured. Intake itself grants implementation authority for that issue only.
5. When explicitly enabled, check all board pages every 30 minutes from the PM Manager chat. Select only open GINNOV/xbook issues in exactly Ready with a case-insensitive match on **both** a configured assignee and the running tool’s routing label. Hold overlapping changes until the dependency commits. Re-read eligibility after the worker starts, move the still-eligible card to In progress and read it back. Respect a human lane change. Recover a partially completed pickup by reusing the same worker. Report only completed pickups and new or changed blockers.
6. A one-off direct pickup preserves defaults. A standing override updates both this project record and the saved schedule. Before enabling automatic intake, test matching, nonmatching, unassigned, missing/wrong label, owner override and quiet retry cases on a scratch board.

## QA and integration

Use [the QA handoff](../.github/QA_HANDOFF.md). Rename to **🧪 QA #N** when the reviewer can open the pinned build. Feedback reopens work in the same **🔧 Fixing #N** chat. Return to QA with a newly pinned build. Merger verifies a clean issue checkout, the tested commit, and a human `qa approved` given after that commit. Integrate exactly that revision into verification. Resolve behavior-changing conflicts through fresh QA. Record the integration SHA, rename to **✅ Merged #N**, finish the review workspace, move to In review with readback, then post **How to test**. Keep the issue open until closure is requested.

Use Anthill design when the user requests plan review, and watch when observation is requested or a cross-issue dependency needs live coordination. Use the issue chat for routine work. If used, link the run to its exact revision.

## Release and retirement

Only Merger handles `ship-it`. Freeze the verification head and compare the entire delta with current main. Require post-commit human QA for each included change. Use one release PR with `Refs #N` references. Run the required checks on that exact head. Refresh the candidate and rerun checks if main advances. For a desktop release follow [the signing, versioning and publishing checklist](../developer.md#cutting-a-desktop-release-agent-checklist), including the matching tag, assets, updater signatures and public manifest checks. Test the shipped behavior before retirement.

Run the cleanup helper from this repository with Git, Node and authenticated GitHub CLI. Fetch current refs before recording. Use the release PR number followed by the issue numbers whose branches follow the `issue-N` convention. For example:

```sh
node script/release-cleanup.mjs record 42 17 21
node script/release-cleanup.mjs plan 42
node script/release-cleanup.mjs apply 42 <verified-delivered-full-commit-sha>
```

Record before squashing. The manifest in the common Git directory under `xbook-releases/<PR>/<head>.json` holds the PR base, reviewed head and separate local/remote tips. Recovery refs pin the recorded commits. If the release head changes, re-review and record the new snapshot. For cherry-picked work, preserve the branch until Merger proves full inclusion and records the integration evidence. The helper conservatively retires ancestry-proven branches only.

Alongside the manifest, record each issue’s chat, worktree, superseded PRs and disposable resource IDs. After delivery, link and close a superseded PR only after verifying its complete delta shipped. Archive idle shipped chats through their owning app, read back their state, and recheck attachments. For an eligible detached task workspace or a released issue checkout, verify its path, exact recorded tip, absence of untracked/ignored user data and idle state before ordinary `git worktree remove` (never force). Preserve dirty, locked, active and shared checkouts. Retire only named disposable resources after checking for remaining consumers. Keep production and shared QA. Run the helper’s plan, review retained exceptions, then apply with the verified landed revision. A retry rechecks live Git and GitHub state. Verify issue links to the PR and landed commit, attach delivery evidence, read the final lane back, and leave the issues open.
