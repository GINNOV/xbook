# XBook · Bookmark to Obsidian

Paste one X post, YouTube video, image URL or local image. XBook gathers the evidence, selects relevant visuals, and writes a Markdown note with citations.

## Start here

First configure an **existing** XBook folder. From `proto1/`, use
`cargo run --locked -- setup --xbook-root "/absolute/path/Vault/Shared/XBook" --vault-prefix "Shared/XBook"`
with your own physical path and the portion relative to your vault. Setup
creates only `Configuration/preferences.json` in XBook and preserves existing
preferences. The machine-local pointer and private runs live in
`$HOME/.xbook`, or set `XBOOK_CONFIG_DIR` to an existing private directory
outside the vault. See [the offline fixture](#test-root-selection-issue-101)
to try this without touching personal settings.

From the repository root, run `./proto1/note`. Paste a link, press Enter to load it, then press Enter again to create your note. Press Enter once more to read it. Use `d` for the capture log or `o` for the folder in Finder.

To skip the prompts, pass the bookmark directly.

```sh
./proto1/note "https://www.youtube.com/watch?v=RGOj5yH7evk"
./proto1/note --max-links 0 --note "Focus on the installation steps" "/path/to/screenshot.png"
./proto1/note --help
```

The launcher uses Cargo and the existing Rust prototype. You can also run `cargo run -- run "<bookmark>"` from this directory. The interactive view lets you change the AI backend with `b`, add context with `x` or run individual stages with `1` through `6`.

## Return to a bookmark

Paste the bookmark again and press Enter. For a completed lesson, the
launcher shows the current path, revision and original check time before
asking what to do. In scripts use `./proto1/note --repeat ACTION <bookmark>`.
Omitting the action lists the choices and stops. A new bookmark still runs
normally. Use `--goal "focus on setup"` or the menu's `g` for one run only.

| Action | Work allowed |
| --- | --- |
| Open · `open` | Read in the terminal or print the note path. No browser, model or new run. |
| Improve from evidence · `improve` | Redraft and review from the verified private checkpoint. No browser. Origin, retrieval and verification dates stay unchanged. |
| Retry gaps · `retry` | Retry failed analysis, unavailable pages, missing captions or failed frame seeks. Rewrite affected sections and review them and their dependent successors. Keep successful captures. |
| Refresh · `refresh` | Capture the origin again and revisit supplementary links under the chosen profile and caps. The old evidence stays in history. |
| Create a separate version · `separate` | Draft and review from saved evidence without browsing. A published lesson gets a new lesson ID and revision in Inbox. |

YouTube and X aliases resolve by source ID. Published images also match by
content. Published notes can move anywhere under Inbox or Knowledge.
Use `--lesson LESSON_ID` to choose between published versions. An unpublished
run stays local. A published update uses the same checks as `publish`, keeping
the old snapshot in Research. Personal headings and their contents survive
a safe update. Generated edits or concurrent changes leave a proposal in
Research. An unidentified or ambiguous note stops the action.

Keep the private run for evidence reuse. Missing or changed evidence never
triggers an automatic capture. A retry leaves unresolved restrictions, policy
limits and conflicts visible. Older linked excerpts without a recorded page
boundary need Refresh. A model provider may require connectivity even when
the source browser stays offline.

### Check repeat actions (issue #105)

Use stable Rust, Node 24 or newer and `npm ci --ignore-scripts` at the
repository root. These commands exercise the pinned binary with synthetic
roots, browser scripts and model stand-ins. No setup or accounts are needed.

```sh
git rev-parse HEAD
./proto1/note --help
KEEP_REPEAT=1 node --test proto1/tests/repeat.test.mjs
```

The Git revision pins the CLI and the `repeat-1` fixture. Omit `KEEP_REPEAT`
for automatic cleanup. Inspect only the printed temporary roots.

1. In the first root, compare the X post and mobile Twitter alias. Open finds
   `Knowledge/Moved.md` without any calls. Improve records only write and
   review. Compare the first two archive check times and the personal tail.
2. Retry requests only the missing install page. Refresh checks the origin,
   manual and install page. Separate produces a different Inbox note. Compare
   the five revision IDs in the trace and the original Research hashes.
3. Check that concurrent and generated edits produce proposals, rejected
   reviews leave no update and damaged checkpoints make no provider calls.
   The remaining cases check an unchanged section, linked analysis, missing
   captions, a single failed frame and an image renamed on disk.

## What you need

- Rust stable with Cargo, plus Ego Lite with `ego-browser` available. Check `ego-browser skill` if the browser cannot start.
- An authenticated AI CLI. XBook looks for Codex, then Claude. Claude runs in bare text-only mode with `ANTHROPIC_API_KEY`. Gemini dispatch is disabled because this adapter cannot isolate tools. Selected inputs may be processed remotely by the configured providers.
- Tesseract for local OCR. On macOS, `brew install tesseract` installs the English language data. Vision can still inspect an image when OCR fails.

## How capture works

All remote navigation and retrieval run in a single background Ego Lite task space for the bookmark, including approved links, media and video frames. XBook uses the browser's existing access. There is no separate API, downloader or mirror fallback. If sign-in or consent blocks capture, complete the step in Ego Lite and start a fresh run.

| Input | Evidence |
| --- | --- |
| YouTube | Metadata, expanded creator description, timestamped transcript when available, and up to 30 top-level comments in the default display order. The profile and any lower caps limit candidate timestamps and vision requests separately. A source thumbnail can identify the video when no frame is suitable. |
| X | The requested status, visible thread context, author follow-ups, replies and attached media. The extractor stops at a recommendation boundary, access gate or scroll limit. Use `--extra-url` to include another known X post. |
| Image | Original asset, attached text from `--note`, OCR, visible details and optional callouts on a copy. Local files require no browser unless a related link is selected. |

Quick allows three external pages at depth one. Deep and Comprehensive allow eight across both levels. The bookmark is depth zero. Only an unresolved question can lead from a selected page to one of its visible links. Failed targets count against the same limit. Use `--max-links 0` to stay on the original source. Public pages may expose only part of a conversation or omit captions. Access restrictions, skipped links, visual decisions and review results are recorded in the run folder.

## Read the result

Use the local run folder printed by the CLI. Keep private checkpoints and debug history out of sync. Open the file ending in `_note.md`. Keep `assets/` beside it so embeds work. A repeated capture gets a new numbered folder and leaves previous results intact.

- `<link_id>_note.md` contains a summary, short sections, inline sources and links to the evidence.
- `<link_id>_debug.md` records what ran, what was skipped and why. The detailed link choices and visual manifest live in `_plan.md` and `_visuals.md`.
- `<link_id>_coverage.md` links topic evidence to sampled frames and the published note. Its companion `_coverage.json` joins outline section and evidence IDs, byte ranges, comment dispositions and question attempts.
- Separate files hold metadata, descriptions, transcripts, comments, threads, OCR and extracted linked pages where applicable. The outline in `<link_id>_outline.json` records sections, exact original byte ranges, selected findings and capture or analysis gaps.

The CLI checks original ranges, citations, commands, URLs and embeds. A
separate reviewer assesses each section against its selections and checks
the transition from the previous section. The factual verdicts and nine
teaching checks share one bounded request. Paraphrases and the importance
of gaps still depend on model judgement. Check the original citations
before relying on the lesson.

Quick allows one extra section edit, Deep two and Comprehensive three
across the run. Only a missing selection or a correction tied to available
evidence can trigger an edit. A revision rechecks the section and its
successors. Essential gaps, incomplete reviews or exhausted budgets leave
the research and debug log without a final note.

## Verify locally

From `proto1/`, run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. Run `node --test tests/workflow.test.mjs` after installing the repository's npm dependencies. These workflow checks use synthetic browser pages and CLI stand-ins with no account or provider calls.

### Test root selection (issue #101)

Use stable Rust on macOS, Git and Node 24 or newer. Install dependencies
with `npm ci --ignore-scripts` at the repository root. From `proto1/`, run
`node --test tests/destination.test.mjs`. Expect five passing `root-1` cases.
They use a disposable vault, a different working directory, synthetic
images and model stubs. The tests reject wrong roots, replaced parents,
links and inaccessible settings, then interrupt OCR and resume after
restoring the mount. Run `cargo test --locked destination` for the
mid-write swap and simulated macOS dataless flag.

To inspect the files yourself, run this in a subshell from `proto1/`.
Only the fixture creates the example vault.

```sh
cargo build --locked
(
  set -eu
  unset XBOOK_ROOT
  cli="$PWD/target/debug/proto1"
  temp=$(mktemp -d)
  trap 'rm -rf "$temp"' EXIT
  base=$(cd "$temp" && pwd -P)
  export XBOOK_CONFIG_DIR="$base/machine"
  prefix="Shared team/Lezioni 📚/XBook"
  root="$base/Vault/$prefix"
  mkdir -p "$root" "$XBOOK_CONFIG_DIR" "$base/other"
  "$cli" setup --xbook-root "$root" --vault-prefix "$prefix"
  cd "$base/other"
  echo '{"profile":"quick","learning":{"examples":"worked examples"}}' > input.json
  "$cli" configure --settings input.json
  "$cli" check-root
  cat "$root/Configuration/preferences.json"
  mv "$base/Vault" "$base/offline"
  if "$cli" check-root; then exit 1; fi
  test ! -e "$base/Vault"
  mv "$base/offline" "$base/Vault"
  "$cli" check-root
)
```

Expect the configured prefix and Quick profile, a suspension naming the
missing root, then the same profile again. The CLI checks `--xbook-root`,
then `XBOOK_ROOT`, then the saved path. An override must match the pinned
physical directory and parent identities. Restore the original directory
and hydrate the files before resuming. For an intentional move or a remount
that changes filesystem identities, use a fresh private configuration
directory and repeat setup. Keep the old directory for its checkpoints.

`configure --settings FILE` replaces preferences using the same JSON as
`run --settings FILE`, including optional `profile`, `default`, `roles` and
`learning`. Use only non-sensitive text. Credential fields are rejected.
Run flags apply once. Publishing into Inbox is a later step.

### Test reviewed lesson assembly (issue #100)

Use stable Rust, Git and Node 24 or newer. Install the root dependencies
with `npm ci --ignore-scripts` on a fresh checkout. From `proto1/` run

```sh
git rev-parse HEAD
KEEP_DRAFTS=1 node --test --test-name-pattern 'synthesis-1|late transcript' tests/drafting.test.mjs
```

The printed SHA pins the CLI and the `synthesis-1` and `research-5` fixtures.
The test uses synthetic pages and model responses. It prints paths for
inspection. Omit `KEEP_DRAFTS` to remove temporary data automatically.

1. Open the `repair` run's `_note.md`. Use the contents link to find
   `git add hello.txt`, followed by `git status` and `git commit -m demo`.
   The test stages just that file and commits it in a temporary Git repository.
   The other file stays untracked. GitHub is unchanged because the commit
   is local. The note identifies `git push` as the next step. No push runs.
2. In `late originals` locate `Recovery key last-caption` and
   `Override key last-page` in Findings. Match `_claims.json` to
   `_outline.json` by evidence ID and hash. The byte ranges in the
   transcript and linked resources contain the original selections.
3. In the interval case, find the 00:00:03 notice beside the staging
   instructions. The quality review lists the disclosure. In `essential`,
   `downstream` and `exhaust` inspect `_debug.md` for the reason the note
   was withheld. The transcript, outline and coverage remain available.
4. Compare the repaired and clean runs. Their Markdown matches. The
   reviewed claim register and section hashes belong to each run's own
   draft revision. Human QA is separate from the automated review.

### Check section drafting (issue #98)

Use stable Rust and Node 24 or newer. Run `npm ci --ignore-scripts` at
the repository root. From `proto1/` run

```sh
git rev-parse HEAD
KEEP_DRAFTS=1 node --test tests/drafting.test.mjs
node tests/benchmark.mjs > target/sections.json
```

The Git revision pins both the CLI and the `lesson-1` fixtures. They use
synthetic pages and model stand-ins. The first command after the revision
prints sample lessons and request sizes. With `KEEP_DRAFTS=1` it also
prints retained draft paths. Omit the variable to delete the samples
automatically. The synthesis test uses a disposable Git repository.

1. Read the three Git sections. The first defines the staging area before
   the named-file example. Look for `git add hello.txt`, the staged result
   in `git status`, and the reason a local commit still needs a push.
   Compare the two runs with and without the sharing goal.
2. Compare the one-line Friday announcement with the English walkthrough.
   Check the Italian labels `Salva modifiche` and `Salvato` and exact code
   `print('caffè')`. The announcement needs no procedure.
3. In the dense case, compare the numbered originals in `requests` at the
   fixture root with the section citations in `<link_id>_draft.json`.
   Every writing call fits the 24,576-byte window including its output
   allowance. Both dated port settings survive in the last section.
   The permanent `research-5` suite separately checks late transcript
   and page facts and admitted images.

The draft stores the shared example, setup, glossary, section prerequisites,
expected results and unchecked claims. Citation ranges are byte offsets in
the original files. The hash identifies the owning segment or image.
Writing uses selected originals and verified image observations. Oversized
sections split at selection boundaries. A single literal that cannot fit,
unresolved references or inconsistent setup stop drafting. Section reviews
use the original selections. Final assembly makes no model request.

### Review a disposable lesson (issue #99)

Use stable Rust with Cargo from `proto1/`. The `review-1` fixture and review
API share the printed Git revision. The test uses a synthetic page, a PNG,
a stub region reader and a stub educational reviewer. It needs no account,
browser, live model or Inbox.

```sh
git rev-parse HEAD
KEEP_REVIEW=1 cargo test --locked review::tests::disposable_lesson -- --exact --nocapture
```

Open the printed folder. Each case keeps `claims.json` and
`x_99_quality_review.md` together. Omit `KEEP_REVIEW=1` to discard the files.

1. In `missing-setup`, the cited steps pass factual review. Teachability
   blocks the lesson and calls for repository setup.
2. With setup restored, `altered-command` substitutes `git add .` for
   `git add -- hello.txt`. The `invented-image` case uses an unknown path.
   Expect unsupported claims and withheld delivery in both cases.
3. The restored `complete` lesson is reviewed. An unavailable reviewer or
   a hidden gap blocks delivery. Only `optional-gap` qualifies for
   `ReviewedWithDisclosures`. The report names the missing keyboard shortcut.

Run `cargo test --locked review::` for the other tampering and review cases.
This exercises the review API in isolation. The fixture uses one exact
claim per line, literal captions read from the cited crop, and separate
`Gap: ` lines for plan-approved optional omissions. Unverified paraphrases
are withheld. Automated assessment grants no human approval. Synthesis,
assembly and publication are separate steps.

### Check linked research (issue #97)

Use stable Rust and Node 24 or newer. Install dependencies with
`npm ci --ignore-scripts` at the repository root. From `proto1/` run

```sh
git rev-parse HEAD
node --test tests/research.test.mjs
node tests/benchmark.mjs > target/research.json
```

The `research-5` fixtures use disposable folders, synthetic pages and model
stand-ins. Each test prints its exact browser calls and research records.
Set `KEEP_RESEARCH=1` for the test command to retain the folders and print
their locations. The CLI and fixtures share the printed Git revision.

1. In the README case, follow the synthetic X post to the repository and
   installation instructions. Expect parents 0 and 1, two page charges and
   one image under the second page with its own time and byte count. Depth
   three stays closed. The permanent `second-level` case requires
   `orchid init --local`.
2. Inspect Deep and Quick. The failed 404 and 503 targets count once each.
   The 503 retries consume recovery time. Expect eight distinct external
   pages in Deep and three in Quick, with no ninth page or Quick child.
   The smaller two-page cap, redirects, cycles, invented links and empty
   findings have separate checks.
3. In the migration case, compare the note with `research` in
   `x_1_coverage.json`. Expect historical `orchid old`, a separately dated
   change to `orchid new` with its own citation, an unresolved newer claim
   and an unverified suggestion. Check each evidence ID and byte range
   against `x_1_outline.json` and `x_1_linked_resources.md`.

First-party classification depends on the planner and page assessment.
A verified change also requires an original selection and an explicit
replacement in the same source quote. Ambiguous wording may stay unresolved.
The verification date records the source check. It does not establish that
a command ran successfully.

### Check topic coverage (issue #95)

Use stable Rust and Node 24 or newer. Run `npm ci --ignore-scripts` at the
repository root, then run these commands from `proto1/`.

```sh
git rev-parse HEAD
KEEP_COVERAGE=1 node --test tests/coverage.test.mjs
```

The SHA pins the CLI and the coverage cases, including the permanent
`research-5` fixtures. The test prints paths to disposable reports. Omit
`KEEP_COVERAGE` to remove them automatically. All inputs, browser actions,
OCR and model answers come from local fixtures.

1. In `git-full`, open the coverage report and follow the first video topic.
   The stage-one-file question links to the frame at 10.25s. Check
   `git add hello.txt` against its pixels and the embed under Findings.
2. In `git-unreadable`, all four captions are available. The conflict
   result stays open after an inconclusive inspection and a filtered
   duplicate. A model pass on the note leaves topic review unchecked.
3. In `git-partial`, find the missing caption at 00:01:00, the unanalysed
   byte range and the rejected blank frame. No vision or OCR call was made.
   In `missing-captions`, the transcript is absent and no seek is attempted.
4. In `long-sources`, locate both late keys in the transcript and linked
   page. In `git-replay`, compare 581 timed captions with five samples,
   30 comment dispositions and the upstream comment limit.

The reports refresh after analysis, sampling and successful publication.
Ranges use zero-based byte offsets with an exclusive end. The first and last
timestamps identify observed captions only. An exact wording match does
not establish attribution. The CLI records frame use from actual embeds.
Publication maps reviewed claims to output headings by evidence ID. Topics
with open visual questions or incomplete analysis stay unchecked.

### Check question-driven video sampling (issue #94)

Use stable Rust and Node 24 or newer. Install dependencies with
`npm ci --ignore-scripts` at the repository root. From `proto1/`, run

```sh
git rev-parse HEAD
node --test tests/sampling.test.mjs
```

The SHA pins the CLI and the `research-5` fixtures. The tests print decisions
from `_visuals.md` and actual ledger counts before deleting the synthetic runs.
The browser, OCR and model are local stand-ins.

1. With one candidate, the long recording skips the welcome panel and asks
   about the final setting beyond character 100,000. No planner supplies a
   time. Check the recovery dialog at target 4101s and actual 4101.25s.
2. With two slots for five chapters, look for 3800s and 10s and three skipped
   questions. In the comment timeline case, look for alternating attempts at
   10, 60, 20, 70, 30 and 80 seconds. Two duplicate setup frames stop that
   topic. Only the result at 80s survives. Six captures cost four vision calls.
3. Check that Quick, Deep and Comprehensive retain at most 1, 2 and 4 answers
   per topic. Quick stops after four vision images even with eight candidate
   slots. A zero cap lists the skipped question without seeking.

The sampler uses transcript topics split by observed transitions and chapter
cues, including validated comment timelines. It uses caption times only.
Direct demonstrations outrank commands and optional planner suggestions.
When slots are scarce, the first pass reserves a final-third sample if available
and spreads the other picks across the timeline. Alternatives stop once their
question is answered. Recovery retries count as attempts on one candidate.
A thumbnail identifies the source only. Samples cannot establish what happened
between frames.

### Replay the visual checks (issue #93)

Use stable Rust, Node 24 or newer and Arial or DejaVu Sans Bold. Run
`npm ci --ignore-scripts` at the repository root. From `proto1/`, run

```sh
git rev-parse HEAD
KEEP_VISUALS=1 node --test tests/visual.test.mjs
```

The SHA identifies both the CLI and the fixture. The three printed folders
contain disposable inputs, a call log and `runs/<id>/`. Omit `KEEP_VISUALS`
to remove the folders automatically. The CLI sees only local stand-ins.

1. Compare the terminal assets at 40s and 70s. The last line changes from
   `--jobs 7` to `--jobs 8`. Only these two frames appear in `calls`, once
   per reader. Check `_debug.md` for the corrupt, blank, blurred, identical
   and recompressed captures.
2. In Deep, compare `assets/input_image.png` and `assets/input_image_annotated.png`.
   Match 1 Gateway, 2 Queue and 3 Worker to the steps in `_note.md`.
   Check `_image_sources.md` for both SHA-256 hashes, original dimensions,
   normalized rectangles, attached caption and separate readings. The raw
   OCR mistake `--force` stays out of the writer input and note.
3. In Quick, the same diagram has only an original, even when the stand-in
   suggests boxes. OCR reports unavailable and the visual transcription survives.

The local checks use sharp edges and repeated horizontal transitions to
estimate readability and text density. The terminal fixture distinguishes a
JPEG quality change from a changed digit using small regions of the reduced
image. Faint or very small text can still be missed. Callouts require visible
detail, a label in the transcription and a matching step. When OCR locates
a label word with high confidence, its center must also fall in the box.
Check the placement manually when reviewing real images.

### Test the launcher and progress (issue #90)

Use stable Rust and Node 24 or newer. Install the locked npm dependencies at
the repository root with `npm ci --ignore-scripts`. From `proto1/`, run

```sh
git rev-parse HEAD
node --test tests/launcher.test.mjs
```

The SHA identifies both the CLI and the disposable fixture. Its private PATH
contains only stand-ins. It uses no browser, account or model.

1. The fixture pastes a URL with the title “Git tutorial”. Expect Deep and a
   reason. It selects Comprehensive, preserves caps of zero links, two comments
   and zero frame candidates, then opens the note and log.
2. Check the stage and direct launch cases. Expect all three profiles, the
   Deep fallback, saved limits and no link requests when the link cap is zero.
3. During a simulated 45-second wait, expect each command to receive feedback
   within 250 ms, before the delayed worker confirms cancellation. Inspection
   shows the Branches chapter, 00:20 target, 18.25 s observed time and buffering.
   After pause, resume and stop, the saved transcript survives. Restart should
   report four attempts across runs of the stage, two captures, one filtered duplicate,
   one inspection, one retained frame and one published embed.

For normal use paste a bookmark, choose a goal with `g` or override with `p`,
then press Enter. The direct equivalents are `--goal "triage"` and
`--profile quick`. Auto uses goal, visible URL or filename hints and previous
local bookmark metadata. It falls back to Deep without a network preview.
Use `l`, `c` and `f` to lower the link, comment and frame candidate caps.
Blank clears a cap. A run keeps its profile across checkpoints.

While busy, type `pause`, `inspect`, `resume` or `stop` and press Enter. Inspect
shows the latest observations and published evidence, including while paused.
Chapter names come from timestamped description lines. Unknown player data
stays unknown. The plan is the latest sample, attempts include repeated seeks,
and retained and embedded counts refer only to published video frames.
Choose a repeat action for completed notes. Use `resume <folder>` at the menu
to verify an interrupted checkpoint. Image input labels identify paths or URLs only.

### Check pause, stop and restart (issue #87)

Use stable Rust and Node 24 or newer. From `proto1/`, run the pinned CLI
against its disposable controller fixture. Both use the revision printed below.
The fixture puts only its stand-ins on PATH. It needs no account or model.

```sh
git rev-parse HEAD
node --test tests/controller.test.mjs
```

1. The first test sends `pause` during the 45-second synthetic frame wait.
   Expect acknowledgement in under 1,000 ms and no new work until `resume`.
   The interrupted attempt retires. The resumed attempt uses the same space.
2. The second test sends `stop` to a stuck child. Expect an unconfirmed browser
   stop. Neither takeover nor a reader-owned page permits resume or cleanup.
   After control returns, expect stage 5, two prior calls charged (analysis and planning),
   no repeated ingest, and a single finish in a separate round.
3. Check that the other tests pass, including late media, duplicate events,
   changed evidence, consent, noisy pipes, blocked OCR and model calls, and
   loss of ownership just before cleanup.

In a terminal, type `pause`, `resume` or `stop` and press Enter. For scripted
input use `run --control`. To restart after stop, use
`cargo run --locked -- resume <run-folder-name>` from `proto1/` with the folder name under the machine-local `runs/` directory.
Only resume your own trusted local runs. Keep the hidden checkpoint files
private. They contain run settings, input context and accounting.
Resume checks the run, source, stage markers, artifact hashes and saved usage.
Changed evidence or inconsistent charges stop the run before browser lookup.
An existing agent-owned space is reused. Takeover, reader pages, a failed or
ambiguous lookup, sign-in or consent stop recovery. Leave those pages alone.

Only a successful Ego Lite inventory with no matching space offers a replacement.
Check the source and next stage in the prompt. Press Enter to leave the run
dormant or type `replace` to continue in a background space. The CLI checks
again before creating anything. The name stays bound to the same run, so an
interruption after creation is safe to retry with `resume <folder>`. Completed
stages stay complete. Browser checks use active time, waiting for your decision
doesn't. New work uses the remaining budget. If a later stage extends a verified
file such as the outline, its prior bytes stay in `.verified-<sha256>`.
The controller waits up to 650 ms for cancellation before terminating its
child. An in-flight browser call may still complete. Only a matching
cancellation event confirms that the browser round stopped.

### Replay a missing space offline (issue #116)

Use stable Rust and Node 24. Install the repository dependencies once with
`npm ci --ignore-scripts` at the repository root. From `proto1/` run

```sh
cargo build --locked
node --test tests/controller.test.mjs
node tests/recovery.mjs missing
```

The replay uses a disposable root and stand-ins for Ego Lite and Codex. It
prints the stages, hashes, operation trace and ledger before the menu and
again on exit, then deletes the fixture. The first resource request was
interrupted. Expect eight verified artifacts, two model calls (overview and
planner), one page charged and Stage 4 pending.

1. Enter `resume yt_12345678901`. Press Enter to decline and Enter again to
   return. No capture or model call runs. Type `q` to inspect the trace, or
   continue in the same menu.
2. Enter `resume yt_12345678901` and type `replace`. Stage 4 reads the guide.
   After completion type `q`. Expect one creation, one guide retrieval, one
   retry and five total calls including linked analysis, writing and review.
   The controller checks all eight original digests and the extended outline.
3. Run `node tests/recovery.mjs interrupt`. Accept as above. Creation succeeds
   but its acknowledgement is lost. Press Enter and repeat the resume command.
   Expect reuse without another prompt or creation. With `owned`, expect reuse
   on the first attempt.
4. Substitute `takeover`, `reader`, `unknown`, `access` or `changed` for
   `missing` in separate runs. Each resume stops without creating a space or
   retrieving a page. For `changed` the edited metadata fails verification.

### Replay destination and primary-content checks (issue #88)

Use Node 24 or newer and the repository npm dependencies. From `proto1/`
run the following commands. The first prints the revision of both the CLI
and its fixtures. The tests use disposable files, synthetic DNS and browser
responses, and no accounts or models.

```sh
git rev-parse HEAD
node --test tests/adapters.test.mjs
```

1. Check the first replay. Video `12345678901` yields “Create a branch.”
   X status `1` yields “Root post” and the README yields “Install the project
   with npm ci.” All three use the same space and only `p1`.
2. Check the access, ownership and missing-content cases. Login or consent
   stops capture. A missing root, ambiguous article or navigation-only page
   yields a gap. Neither outcome publishes evidence for that operation.
3. Check the media replay. A verified CDN redirect yields the original
   response bytes once. A blocked intermediate hop never receives a request.

Document navigation requires a public DNS result and a verifiable browser
response for each hop. The browser resolves its own connection separately.
This checks capture destinations, not every subresource loaded by a site.
A changed article path, missing network evidence or unreadable primary
section can prevent capture. Comments alone cannot replace a missing video.
The workflow suite separately verifies that a gated primary leaves no new note.

### Probe browser controls after EOF (issue #86)

Use stable Rust and Node 24 or newer in `proto1/`. The CLI and synthetic
fixture share the revision printed by the first command. No npm packages,
account, model, or existing archive are needed for this probe.

```sh
git rev-parse HEAD
cargo test --locked fetch::ego::exchange -- --nocapture --test-threads=1
```

1. In `after_eof_controls`, two Node children read the embedded script through
   EOF for the same run and operation. One returns a synthetic article. The
   other waits for a missing video. After a heartbeat the fixture sends pause.
   Expect a numbered `Paused` event for command 1 within one second.
2. The fixture sends stop while paused. Expect `Cancelled` for command 2
   within one second, one wait call, no accepted late success from either
   attempt, an empty Research directory and removal of the temporary files.
3. The other cases check stop before the first action, success already in
   transit and a failed capture. Partial files, malformed JSON, wrong IDs,
   duplicate events and out-of-order events cannot advance the reader.

For a separate compatibility check, install Ego Lite, review `ego-browser skill`
and run the following command. This opt-in test serves a synthetic HTML page
on loopback, uses one background task space and finishes it in a separate
round after the same two acknowledgements. The normal CLI still rejects
loopback capture targets.

```sh
cargo test --locked ego_loopback -- --ignored --nocapture
```

The request carries the script inputs, private system temporary directory
and v1 run, operation and attempt identity. Each side publishes numbered
JSON files by rename. Only a matching completion releases saved evidence to
the caller. The script checks controls before browser calls, every 250 ms
during readiness waits and every 200 ms while paused. An in-flight navigation,
fetch or evaluation must return before the next check. Pause holds until
stop in this probe. The controller fixture above exercises resume.

### Inspect the v1 record fixture

With stable Rust and Cargo, run this from `proto1/` at the revision under review.
The fixture is part of that revision. It uses a temporary directory, synthetic
images and a stub model description. It needs no browser, accounts or AI CLI.

```sh
cargo test --locked inspect_v1 -- --nocapture --test-threads=1
```

1. Compare the three image records. `original.png` and `renamed.png` share a
   64-character SHA-256 ID. Replacing the PNG under the same name changes it.
2. Find the YouTube source. Its two aliases (`youtu.be` and `youtube.com/watch`)
   share video ID `abcd1234_-0`.
3. Compare the two drafts. The lesson ID, run ID and transcript hash stay the
   same. The revision IDs and generated hashes differ. Each claim points to the
   original timed evidence. Fresh runs of the fixture generate new IDs.

This fixture exercises the in-memory contract. The launcher still uses its
existing run folders and does not write record files.

### Inspect checkpoint recovery (issue #85)

Use stable Rust and Cargo in `proto1/`. The fixture and CLI share the revision
printed by the first command. The test creates a private temporary directory,
runs a stub on two synthetic pages and removes the directory on exit.

```sh
git rev-parse HEAD
cargo test --locked inspect_checkpoint -- --nocapture --test-threads=1
```

1. On reopening, look for five hits across branches `a` and `b`. Usage remains
   10 input tokens, 5 output tokens and 50 ms.
2. After `Changed a on disk`, expect misses for `a`, `a-summary` and `a-review`.
   Both `b` units still hit. The test checks this twice, including after a
   restart, then rebuilds the three missing units and checks all five again.
3. Look for the v2 warning and `unchanged bytes`. The test must pass.

Run `cargo test --locked checkpoint` for interruption, refresh, attribution,
partial work, path confinement and dependency changes. The storage module
assumes one writer per private run directory. The launcher still creates
fresh run folders. This fixture requires no browser, provider or vault.

### Replay frame recovery (issues #81 and #89)

Use Rust stable and Node 24 or newer. In a fresh checkout install the locked npm dependencies at the repository root with `npm ci --ignore-scripts`. From `proto1/` run the following checks or use the full workflow command above.

```sh
git rev-parse HEAD
node --test --test-name-pattern='Git replay|frame recovery' tests/workflow.test.mjs
node --test tests/controller.test.mjs
```

The test builds the local CLI and runs its Ego Lite script against a synthetic 1:08:30 player. It checks 581 segments and 63,266 characters in the saved transcript Markdown, 30 comments and three linked pages. Fixed synthetic captions mark 06:48, 08:22, 11:21, 14:54 and 54:34 with a five-frame budget. This isolates capture from timestamp discovery. Each case prints ordered events in seconds and retained filenames before removing its temporary directory. Existing runs are untouched.

- **Second seek unavailable** — Deep tries 502 three times. The visuals report records the gap at 08:22. Expect unchanged image bytes at 408, 681, 894 and 3274 seconds. The original `fb38057` trace stays in `baseline` for comparison. That run stopped after 502 and kept only `frame_01_408s.jpg`. The injected stall does not identify the historical cause.
- **Healthy player** — All five seeks succeed on their first attempt.
- **Ad and seek checks** — The simulated clock advances in steps of at most 250 ms. Expect one native skip each at 500 and 1000 ms, then one at 1500 ms during a mid-roll. The advertiser link stays untouched. Only the content frame survives. A buffer that advances for 15 seconds succeeds. Four 45-second waits exhaust Deep recovery and the next healthy target still succeeds.
- **Interruption** — Takeover during the retry at 45:00 stops capture before 54:34. The controller checks confirm that stopping an ad wait keeps usage on restart. Resume repeats the interrupted stage after checking ownership and previously committed evidence.

A continuous ad sequence has up to 45 seconds per attempt. A seek stalls after 10 seconds without progress. The run's active and recovery balances can shorten these waits. Only stalled seeks and ad timeouts qualify for retry. Unknown duration, changed identity or undecoded frames cannot supply an image. An unrecognized skip control is left alone. All player cases use synthetic DOMs and stub models.

### Compare the permanent benchmarks (issue #84)

Use the same prerequisites as the replay above. The full Node workflow runs
all eleven cases on every pipeline check, plus the fixed-seek controls. To
compare two runs from `proto1/` (or save the first report before changing builds):

```sh
cargo build --locked
node tests/benchmark.mjs > target/before.json
node tests/benchmark.mjs > target/after.json
node tests/compare.mjs target/before.json target/after.json
```

Keep reports outside tracked files. Check the build SHA (a dirty tree is marked),
fixture revision, input hash and profile. Compare only matching inputs. The comparison
prints after-minus-before times in milliseconds, model call and token changes,
claim coverage and unresolved gaps. A timing difference alone does not fail
a run. The historical 93.4 of 152.7 seconds is context only.

- The six stage times come from CLI progress events. Component timings are
  nested in those stages. Browser startup ends at fake task creation. Ad wait
  and seek measure simulated readiness checks. Filtering measures the frame
  inspection stub separately from the other model calls. OCR uses a Tesseract
  stand-in. Zero means no measured work. This does not predict live latency.
- Calls count text and vision requests including filtering. Token estimates
  round each four UTF-8 bytes up to one token per request and response, excluding
  image bytes. Limits in `tests/manifest.mjs` use observed calls and approximately
  10% token headroom rounded up. Investigate increases before changing limits.
  The extra recapture checking personal edits is excluded from the cost sample.
- Each case runs the local debug binary in disposable storage. The offline
  writer copies marked observations it actually receives. Image observations
  are keyed by file contents. The oracle checks facts, attribution, retained
  assets, boundaries and gaps independently of the stub review. This measures
  evidence flow and delivery safeguards. Writing quality still needs human review.

Only Git uses fixed candidate times. Other screen cues come from the supplied
transcript. The long case injects a recovery key after 100,000 characters and
an independent override key near the end of the first linked page. Try removing
only the latter from the delivered sample in memory:

```sh
node tests/benchmark.mjs --omit-linked > target/missing.json
node tests/compare.mjs target/before.json target/missing.json
```

Expect a nonzero benchmark exit and `missing:linked` under `long-sources`,
with the Git control unchanged. No source or saved personal note is edited.

With `research-5` all claims are required. The planner uses primary
analysis first. Each linked page gets bounded analysis before the next
decision. This raises measured calls from 15 to 18 in Git replay, four
to six for the second level and four to five for the dated conflict.
The constrained long case uses 32 calls and about 51,000 estimated tokens.
The profile ledger reserves the full output allowance on each call.

### Inspect long evidence (issue #91)

Use stable Rust and Node 24 or newer. Install the repository dependencies
with `npm ci --ignore-scripts` at the root. Run these commands from `proto1/`.
The printed revision identifies the CLI and fixtures. Both tests run the
real CLI in disposable folders with synthetic pages and model stand-ins.

```sh
git rev-parse HEAD
node --test tests/evidence.test.mjs
```

1. The first test uses `--analysis-bytes 24576`. Check the printed
   `research-5` objectives for `Recovery key amber-73` and `Override key indigo-42`.
   It checks each original range against the captured bytes and requires
   the final screen without a replay timestamp. The 30-comment limit is explicit.
2. The second removes the captions, closes a section on a linked page and
   disables comment capture. Expect transcript unavailable, comments disabled
   and hidden section on Link #1. The description stays separate from speech.

Each outline section owns a half-open range of segment indices. Each segment
owns a disjoint UTF-8 byte range in its named Markdown file. Look up a
finding by its evidence ID and half-open byte range. `Segment::lookup` checks
the ID, byte limit, boundaries and segment hash before returning the original.
The outline covers captured text only. Quiet intervals between observed
timestamps may split topics but do not establish missing speech. Empty or
untimed rows appear as gaps. Comments are a visible sample. Hidden material
and skipped links remain unavailable. A failed or invalid assessment leaves
an analysis gap for the affected segment.

The default 32,768-byte analysis window reserves 16,384 bytes for output
and 2,048 for instructions, glossary and references. Up to 160 bytes of
prior context are read-only. Batch sizes include JSON escaping. Planning,
writing and review use separate bounded excerpts of the originals. The
complete outline survives when those excerpts omit selections.

### Check conversation coverage (issue #92)

New X and YouTube captures produce `<link_id>_comment_analysis.md`. Read
`comments.dispositions` and `comments.questions` in `<link_id>_outline.json`
for the same decisions and proposed corrections. Each ID has one decision.
Its `sections` are zero-based outline indices with corresponding `roles`.
Repeated observations share a decision. Where a permalink is missing, a
YouTube row uses `local:<position>` and an unidentified X quote uses
`quote:<containing status>` with unknown attribution. These IDs are local
to the capture. A missing model assessment leaves a gap.

Use stable Rust and Node 24 or newer with `npm ci --ignore-scripts` at the
repository root. From `proto1/`, run the disposable `conversation-1` fixture.
It prints the analysis before removing the runs. It uses synthetic pages
and stub models, with no authenticated browser or model required.

```sh
git rev-parse HEAD
node --test tests/comments.test.mjs
```

1. Check 33/33 X IDs. Alice wrote root 1, continuation 2 and exchange 31.
   Bob's correction 30 needs verification. Carol's post 32 quotes Dan's 808.
   Recommendation 90 is absent. The lower-cap case stops at ID 2.
2. Check 30/30 YouTube IDs despite identical display names. The zero-like
   `yt30` appears under Questions. The popular `yt1` contributes chapter cues
   at 0 and 200 seconds. The next observed caption starts the new section
   at 00:04:53. The test checks that the timeline text stays out of the
   writing prompt. Cues must start at zero, increase and stay within the
   observed caption range. They establish no facts or speech.
3. Check distinct empty, disabled and unavailable reports. Only an explicit
   zero or empty message indicates an empty discussion. The profile cap and
   access and recommendation stops still limit coverage.

### Inspect the research budget (issue #83)

Use stable Rust and Cargo in `proto1/`. The fixture shares the build revision
printed by Git. It uses synthetic calls, a simulated clock and an in-memory JSON
round trip. It needs no credentials, browser or model.

```sh
git rev-parse HEAD
cargo test --locked inspect_quick_ledger -- --nocapture --test-threads=1
```

1. Quick holds one review call, 10,000 tokens and one image. After the first
   transcript part consumes 40,000 tokens, a 10,002-token optional batch is
   declined in full. Only 10,000 are available.
2. The remaining mandatory part needs 10,001 tokens. The restored ledger says
   incomplete, retains the first call and refuses a same-budget restart.
3. The fixture explicitly selects Deep. Replaying the first part is refused.
   The remaining part and review finish with three total calls, 60,001 tokens
   and one image. Missing usage keeps the estimate and missing prices stay unknown.

The table lists ledger ceilings. The launcher applies the comment, page and
candidate and depth caps and saves the selected ledger for active time
and estimated model calls, tokens and images across interruptions. Estimates
use one input token per four bytes rounded up and 4,096 output tokens per call.
The review hold is 10,000 input tokens in Quick or 50,000 in the other profiles,
plus 2,048 output tokens.

| Allowance | Quick | Deep | Comprehensive |
| --- | ---: | ---: | ---: |
| Comments / pages / depth | 10 / 3 / 1 | 30 / 8 / 2 | 30 / 8 / 2 |
| Candidates / vision images / kept per topic | 8 / 4 / 1 | 40 / 20 / 2 | 100 / 40 / 4 |
| Retries after first / recovery seconds / extra edits | 1 / 60 / 1 | 2 / 180 / 2 | 3 / 360 / 3 |
| Calls / combined tokens / active minutes | 16 / 60,000 / 8 | 64 / 240,000 / 25 | 128 / 480,000 / 50 |
| Annotations and freshness checks | No | Yes | Yes |

All profiles require every available transcript part and successful review.
Supply the complete part count and a bounded review request when creating the
ledger. Submit required and optional batches separately. Use the same work ID
for retries. Advance the monotonic clock through waits and pause before idle.
A restored ledger starts paused. Reconcile pending attempts before retrying.

### Check model routing (issue #96)

Use stable Rust, Cargo, Node and the repository's `sharp` and `jsdom` dependencies.
From `proto1/`, run the disposable `roles-1` fixture. It supplies its own
browser and model processes. The printed revision covers both CLI and fixture.

```sh
git rev-parse HEAD
node --test tests/roles.test.mjs
```

The test writes a temporary settings file like this. Model names are stand-ins.

```json
{
  "default": { "backend": "codex", "model": "general", "vision": true },
  "roles": {
    "comments": { "model": "discussion" },
    "review": { "backend": "claude", "model": "checker" }
  },
  "learning": {
    "knowledge_level": "advanced",
    "explanations": "short",
    "examples": "real",
    "troubleshooting": "check error codes",
    "visuals": "prefer diagrams"
  }
}
```

1. Check the printed role rows. Expect separate comment and review models,
   input IDs, 60 reported input tokens and 7 output tokens per stub call.
2. The first run passes `--lesson-goal "beginner walkthrough"`. Expect
   “Beginner lesson”, then “Standard lesson” for the same input without
   that flag. Only the writer receives preferences. An interrupted run
   keeps its goal in its private checkpoint until completion.
3. Expect zero requests for incompatible vision routes. Only the selected
   image reaches the supported vision model. The cache test repeats analysis,
   then changes the backend and evidence. Only the identical call hits.

`--settings FILE` reads JSON without editing it. Role keys are `planning`,
`comments`, `transcript`, `vision`, `writing` and `review`. Each override
replaces a route and inherits the active backend if omitted. Named Codex
image models require `"vision": true`. Optional `context_tokens` sets the
estimated context limit including output allowance. Usage stays estimated
when the CLI omits token counts. Cost stays unknown.

In the private run folder, parse the second element of `.jobs.json` as JSON.
Each `models` row links to `ledger.attempts[ticket]` for usage. A cache hit
has no ticket. The default analyst can combine comments and transcript
segments in one call (`includes_comments`). Overriding either role splits
those inputs. Writing and review always run separately without cache reuse.
