# proto1 — Bookmark-to-Obsidian Grounded Research Prototype

> **PROTOTYPE — throwaway code answering one question.**

## Question This Prototype Answers

**Can an AI-assisted pipeline take a single bookmark (YouTube video, X post/thread, or image), collect bounded multi-source evidence into inspectable `<link_id>_*.md` temp files, select & annotate real visuals (never invented/generated images), and synthesize a strictly grounded, human-readable Obsidian note—with full decision traceability in `<link_id>_debug.md`—at high enough quality to be genuinely useful?**

## One Command to Run

From `/Volumes/AIWork/xbook/proto1`:

```bash
# Interactive terminal app (step-by-step or full run, live state view)
cargo run

# Direct non-interactive end-to-end run (fast iteration & debugging)
cargo run -- run "https://www.youtube.com/watch?v=..."

# With a specific local AI CLI backend (claude | codex | gemini)
cargo run -- run --backend claude "https://x.com/..."

# With extra X thread/reply URLs (useful when X gates public replies without API)
cargo run -- run "https://x.com/user/status/111" --extra-url "https://x.com/user/status/222"

# Direct local image or image URL
cargo run -- run "/path/to/screenshot.png"
```

## Architecture (Portable Core + Thin Throwaway TUI)

- `src/model.rs` — Pure state model, pipeline stages, artifact manifest, budgets, and debug trace structs (zero terminal code).
- `src/pipeline.rs` — Stage-by-stage orchestration (`ingest -> ocr/media -> plan links -> fetch links -> extract/annotate visuals -> synthesize & audit`).
- `src/fetch/` — Real extractors:
  - `youtube.rs` — `yt-dlp` (metadata, description, transcript with timestamps, top 30 comments) + `ffmpeg` (keyframe extraction).
  - `x.rs` — Navigates the X URL in **Ego Lite (`ego-browser`)** using your logged-in session to capture the full author thread (teaser + subsequent self-replies) and top community comments for free, with automatic fallback to public FxTwitter / VxTwitter / Syndication if Ego Lite is unavailable.
  - `image.rs` — Image download/copy + `tesseract` OCR + image metadata.
  - `links.rs` — Strictly bounded (depth 1, max 3 links) GitHub README + web article + real diagram image fetcher.
- `src/ai.rs` — Local AI CLI adapter (`claude`, `codex`, `gemini`) supporting both pure text and multimodal image inspection.
- `src/annotate.rs` — Pure Rust editorial image markup (callout boxes, arrows, numbered badges, captions) drawn onto real extracted frames or source images.
- `src/tui.rs` — Thin throwaway interactive terminal UI exposing every stage, temp file, and debug trace.

## Output Layout

Every run writes an Obsidian-ready folder at `proto1/runs/<link_id>/`:

- `<link_id>_metadata.md`
- `<link_id>_description.md` (YouTube)
- `<link_id>_transcript.md` (YouTube)
- `<link_id>_comments.md` (YouTube top 30 / X replies)
- `<link_id>_thread.md` (X)
- `<link_id>_ocr.md` (Images & X attached images)
- `<link_id>_plan.md` (Anti-rabbit-hole link pursuit & pruning decisions)
- `<link_id>_linked_resources.md` (Depth-1 fetched content from approved links)
- `<link_id>_visuals.md` (Selected real images/frames + visual verification & markup specs)
- `<link_id>_note.md` (Final human-readable Obsidian note with `![[assets/...]]` embeds)
- `<link_id>_debug.md` (Succinct trace of every step, prompt decision, skip reason, and grounding check)
- `assets/` (Downloaded images, extracted video frames, and `*_annotated.png` markups)

## Prerequisites (Already Installed on This Machine)

- `rustc` / `cargo`
- `yt-dlp`, `ffmpeg`, `tesseract`
- At least one authenticated local AI CLI: `claude`, `codex`, or `gemini`
