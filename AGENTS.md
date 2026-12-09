# Repository Guidelines

## Project Structure & Module Organization
- `src/app`: Next.js App Router pages, layouts, and API routes.
- `src/app/api`: Server endpoints (e.g., `/api/import`, `/api/enrich`).
- `src/lib`: Server-side helpers (X API fetcher, LLM client, DB access).
- `prisma/`: Prisma schema and migrations; SQLite database is `dev.db` in repo root.
- `public/`: Static assets.

## Build, Test, and Development Commands
- `npm run dev`: Start the local dev server.
- `npm run build`: Build the production bundle.
- `npm run start`: Run the production server (after build).
- `npm run lint`: Run ESLint.
- `npx prisma migrate dev`: Apply schema changes to the local SQLite DB.
- `npm run worktree:setup` / `bash scripts/setup-worktree.sh`: Bootstrap a git worktree (env copy, npm ci, Prisma). Prefer isolated worktrees for multi-step agent work; see `developer.md`.
- `npm run package:desktop`: Signed macOS desktop package + updater manifests (see below).

## Issue-to-release workflow

- XBook uses `GINNOV/xbook`, default branch `main` and shared QA branch `verification-1`. See [the project settings and issue workflow](docs/issue-workflow.md) for board configuration, intake owners, label hygiene, QA, release and recovery. Automatic Ready-lane intake starts disabled.
- Use [XBook PM Manager](.agents/skills/xbook-pm-manager/SKILL.md) for `setup-repo`, triage and `issue N`. Use one issue chat and worktree per issue. Use [XBook Merger](.agents/skills/xbook-merger/SKILL.md) for post-commit `qa approved`, shared verification and `ship-it`. Keep the original issue open unless the user asks to close it.
- Follow [the QA handoff](.github/QA_HANDOFF.md) for pinned web and desktop builds, review evidence and issue comments. For release, record the candidate before squash, verify the delivered build and use `node script/release-cleanup.mjs` as described in the workflow.

## Git Worktree Location Rule

- Keep worktrees under the code directory in `worktrees/Xbook/<worktree-name>`. On the team Mac the root is `/Volumes/AIWork/code/worktrees/Xbook`. A Windows primary clone at `C:\code\xbook` uses `C:\code\worktrees\Xbook`.
- From the primary clone run `node script/setup-agent-worktrees.mjs` once for the permanent roles. Use an isolated `issue-N` checkout for issue work.

## Desktop releases (agent trigger)

When the user says **cut a desktop release**, **ship desktop**, **release the app**, **publish desktop update**, or equivalent:

1. Follow the full checklist in [developer.md → Cutting a desktop release (agent checklist)](developer.md#cutting-a-desktop-release-agent-checklist).
2. That means: semver bump (three version files + CHANGELOG), load signing key from 1Password (`op://GI Business/XBook Console Tauri Update Keys/Private key`) or `~/.tauri/xbook.key`, `npm run package:desktop`, commit `update.json` + version bumps, tag `xbook-vX.Y.Z`, `gh release create` with all `dist-release/*` assets and `--notes-file dist-release/RELEASE_NOTES.md` (short headlines + changelog link, not a bare filename), merge to **main**, verify public `latest.json` / `update.json` return 200.
3. Do **not** treat “push to main” or a local Next build as a desktop release. Installed apps only update from a **new signed GitHub release** with a higher version.

Details (auto-updater endpoints, key rotation, platform notes): [developer.md](developer.md#versioning-and-releases).

## Product promo video (Remotion)

When the user asks to **update the trailer**, **re-render promo**, or **edit the product video**:

1. Work in `promo/trailer/` (Remotion composition `XBookTrailer`).
2. Preview: `npm run promo:studio` (after `npm run promo:install` once).
3. Render MP4: `npm run promo:render` → `promo/trailer/out/xbook-trailer.mp4`.
4. See [promo/trailer/README.md](promo/trailer/README.md) for scene list and screenshot hooks.

Do not confuse this with a desktop release — the trailer is marketing source code, not the Tauri app.

## Coding Style & Naming Conventions
- Language: TypeScript with Next.js App Router.
- Indentation: 2 spaces; use double quotes in TS/TSX (matches existing code).
- File naming: `PascalCase` for components, `camelCase` for utilities.
- Linting: ESLint via `eslint-config-next`.

## Testing Guidelines
- Vitest runs unit and disposable-SQLite integration tests in `tests/unit`: `npm test`, or `npx vitest run tests/unit/<file>.test.ts` for focused checks.
- Database export regression: `npm test -- tests/unit/db-export.test.ts`. Backup naming: `npm test -- tests/unit/backup-download-name.test.ts tests/unit/database-backup-download.test.ts tests/unit/DatabaseSettings.test.tsx`.
- Playwright runs Chromium workflow checks in `tests/e2e`: `npm run test:e2e`. Playwright creates, migrates, and deletes a temporary database automatically. Use Node 24 for native SQLite checks.
- Durable operation acceptance: `npm test -- tests/unit/operation-job-real-db.test.ts tests/unit/import-job-real-db.test.ts`. UI workflows: `npx playwright test tests/e2e/operation-observer.spec.ts tests/e2e/folder-import.spec.ts tests/e2e/settings-draft.spec.ts`. These use isolated SQLite databases and loopback or mocked providers.
- Optional live-model acceptance is separate from default tests: see `tests/live/README.md` and `vitest.live.config.ts`. It requires explicit endpoint/model authorization and uses a newly migrated disposable SQLite fixture.
- TypeScript: `npx tsc --noEmit`. Production verification: `npm run build`. Tests use synthetic data and mock providers by default. The Playwright server explicitly blanks account/model environment keys and uses closed loopback provider defaults, so copied .env files cannot enable real account or model calls. Provider workflows configure their loopback fixtures in the disposable database.


## Commit & Pull Request Guidelines
- Commit messages in history are short, imperative sentences (e.g., "added hash system"). Follow that pattern unless you introduce a formal convention.
- PRs should include a clear summary, steps to validate, and screenshots for UI changes.

## Security & Configuration Tips
- Store secrets in `.env.local` (see `.env.local.example`).
- Configure accounts and model endpoints in Settings. Environment variables are optional developer fallbacks. X bookmark import requires user OAuth; a bearer token alone is insufficient.
- LM Studio default endpoint is `http://localhost:1234/v1`.
- Ollama default OpenAI-compatible endpoint is `http://localhost:11434/v1`.
