import { setupRoot, localConfig } from "./root-fixture.mjs";
import { codexFixture } from "./codex-fixture.mjs";
import { screen } from "./visual-fixture.mjs";
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  readdirSync,
  existsSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { benchmark, binary, buildCli } from "./benchmark.mjs";
import { fixtures, replayTargets as targets } from "./manifest.mjs";
import { score } from "./oracle.mjs";

buildCli();

function fixture(t, maxFrames = 0) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  setupRoot(cwd);
  writeFileSync(join(cwd, "ego-browser"), '#!/bin/sh\nexec node "$FIXTURE"\n', {
    mode: 0o700,
  });
  const model = String.raw`
prompt=$(cat)
case "$prompt" in
  *"Analyse evidence segments"*)
    printf '%s' "$prompt" | node "$ANALYST" ;;
  *"inspecting a real bookmarked image"*)
    echo '{"visual_description":"Source image","cleaned_text":"Captured text"}' ;;
  *"selecting key video frames"*)
    echo "$FRAME_PLAN" ;;
  *"Inspect this real video frame"*)
    echo '{"keep":true,"answer":"Synthetic frame"}' ;;
  *"disciplined research planner"*)
    if [ -n "$LINK_PLAN" ]; then
      echo "$LINK_PLAN"
      exit 0
    fi
    echo '{"pursue":[{"url":"https://invented.example.org","reason":"","what_to_extract":""},{"url":"https://docs.example.org/guide","reason":"Documentation","what_to_extract":"Details"}],"skip":[],"reasoning_summary":"Read the guide."}' ;;
  *"Review one section"*|*"Obsidian note"*)
    printf '%s' "$prompt" | node "$WRITER" ;;
  *) exit 1 ;;
esac
`;
  writeFileSync(join(cwd, "tesseract"), "#!/bin/sh\necho header\n", {
    mode: 0o700,
  });
  return {
    cwd,
    run(url, env = {}, options = []) {
      writeFileSync(
        join(cwd, "codex"),
        codexFixture(model, {
          WRITER: join(import.meta.dirname, "draft-model.mjs"),
          ANALYST: join(import.meta.dirname, "evidence-model.mjs"),
          REVIEW: "PASS",
          ...env,
        }),
        { mode: 0o700 },
      );
      return spawnSync(
        binary,
        ["run", "--max-frames", String(maxFrames), ...options, url],
        {
          encoding: "utf8",
          cwd,
          env: {
            ...localConfig(cwd),
            PATH: cwd + ":" + process.env.PATH,
            FIXTURE: join(import.meta.dirname, "browser-fixture.mjs"),
            ...env,
          },
        },
      );
    },
    read: (file) => readFileSync(join(cwd, file), "utf8"),
    exists: (file) => existsSync(join(cwd, file)),
  };
}

test("one Ego Lite task reads the video, 30 comments and only the approved page", (t) => {
  const f = fixture(t);
  const result = f.run("https://youtu.be/12345678901");
  assert.equal(result.status, 0, result.stderr);
  const base = "runs/yt_12345678901/yt_12345678901_";
  assert.match(f.read(base + "transcript.md"), /\[0:01\] Example/);
  const comments = f.read(base + "comments.md");
  assert.match(comments, /Comment 29/);
  assert.doesNotMatch(comments, /Comment 30/);
  assert.match(f.read(base + "linked_resources.md"), /Real documentation/);
  assert.doesNotMatch(f.read(base + "linked_resources.md"), /Navigation/);
  assert.match(f.read(base + "note.md"), /Evidence/);
  const rounds = f.read("rounds").trim().split("\n");
  const name = rounds[0].slice("create ".length);
  assert.deepEqual(rounds, [
    "create " + name,
    "https://www.youtube.com/watch?v=12345678901",
    "reuse " + name,
    "https://docs.example.org/guide",
    "reuse " + name,
    "finish " + name,
  ]);
});

const pages = ["guide", "branches", "remotes"].map(
  (path) => "https://docs.example.org/" + path,
);

// fb38057 stops at the first extraction error. Keep this oracle when adding recovery.
const baseline = {
  events: ["seek 408", "captured 408", "seek 502", "timeout 502"],
  files: ["frame_01_408s.jpg"],
};

async function replay(t, stuckAt) {
  const f = fixture(t, targets.length);
  for (const seconds of targets) {
    await screen("Git replay " + seconds)
      .jpeg()
      .toFile(join(f.cwd, seconds + ".jpg"));
  }
  const result = f.run("https://youtu.be/12345678901", {
    STUCK_AT: stuckAt,
    FRAME_PLAN: JSON.stringify({
      frames: targets.map((timestamp_sec) => ({
        timestamp_sec,
        reason: "Git demo",
      })),
    }),
    LINK_PLAN: JSON.stringify({
      pursue: pages.map((url) => ({
        url,
        reason: "Git",
        what_to_extract: "Details",
      })),
      skip: [],
      reasoning_summary: "Read three pages.",
    }),
  });
  assert.equal(result.status, 0, result.stderr);
  const dir = "runs/yt_12345678901/";
  const read = (suffix) => f.read(dir + "yt_12345678901_" + suffix + ".md");
  assert.match(read("metadata"), /Duration: 01:08:30/);
  const transcript = read("transcript");
  assert.equal(transcript.length, 63_266);
  assert.equal(transcript.match(/^\[/gm)?.length, 581);
  assert.equal(read("comments").match(/^## /gm)?.length, 30);
  const resources = read("linked_resources");
  assert.deepEqual(
    [...resources.matchAll(/^Real documentation (\S+)/gm)].map((m) => m[1]),
    pages,
  );
  assert.deepEqual(
    [...read("debug").matchAll(/^- `\[([\d:]+)\]` \(\d+s\) —/gm)].map(
      (m) => m[1],
    ),
    ["06:48", "08:22", "11:21", "14:54", "54:34"],
  );
  const events = f
    .read("rounds")
    .split("\n")
    .filter((line) => /^(seek|captured|timeout) /.test(line));
  const files = readdirSync(join(f.cwd, dir, "assets")).sort();
  for (const file of files) {
    const seconds = file.match(/_(\d+)s\.jpg$/)[1];
    assert.deepEqual(
      readFileSync(join(f.cwd, dir, "assets", file)),
      readFileSync(join(f.cwd, seconds + ".jpg")),
    );
  }
  const coverage = JSON.parse(f.read(dir + "yt_12345678901_coverage.json"));
  assert.equal(coverage.retained, files.length);
  assert.equal(coverage.embedded, files.length);
  assert.equal(
    coverage.frames.attempted,
    events.filter((e) => e.startsWith("seek ")).length,
  );
  const visuals = read("visuals");
  assert.deepEqual(
    [...visuals.matchAll(/Original File:\*\* `assets\/([^`]+)`/g)].map(
      (m) => m[1],
    ),
    files,
  );
  t.diagnostic(JSON.stringify({ events, files }));
  return { events, files, visuals };
}

test("Git replay with second seek unavailable", async (t) => {
  const { events, files, visuals } = await replay(t, 502);
  assert.deepEqual(events, [
    ...baseline.events,
    "seek 502",
    "timeout 502",
    "seek 502",
    "timeout 502",
    ...targets.slice(2).flatMap((s) => ["seek " + s, "captured " + s]),
  ]);
  assert.deepEqual(files, [
    ...baseline.files,
    "frame_03_681s.jpg",
    "frame_04_894s.jpg",
    "frame_05_3274s.jpg",
  ]);
  assert.match(
    visuals,
    /\[08:22\]` extraction failed: Video seek timed out after 3 attempts/,
  );
});

test("Git replay with healthy player", async (t) => {
  const { events, files, visuals } = await replay(t);
  assert.deepEqual(
    events,
    targets.flatMap((s) => ["seek " + s, "captured " + s]),
  );
  assert.deepEqual(files, [
    "frame_01_408s.jpg",
    "frame_02_502s.jpg",
    "frame_03_681s.jpg",
    "frame_04_894s.jpg",
    "frame_05_3274s.jpg",
  ]);
  assert.doesNotMatch(visuals, /extraction failed/);
});

async function player(t, mode, times = [2700]) {
  const f = fixture(t, times.length);
  for (const seconds of times)
    await screen("Demo " + seconds)
      .jpeg()
      .toFile(join(f.cwd, seconds + ".jpg"));
  const result = f.run(
    "https://youtu.be/12345678901",
    {
      PLAYER: mode,
      FRAME_PLAN: JSON.stringify({
        frames: times.map((timestamp_sec) => ({
          timestamp_sec,
          reason: "demo",
        })),
      }),
    },
    ["--max-links", "0"],
  );
  const trace = f.read("rounds");
  t.diagnostic(
    trace
      .split("\n")
      .filter((line) => !/^(create|reuse|finish|https)/.test(line))
      .join(" "),
  );
  const dir = "runs/yt_12345678901/";
  const files = readdirSync(join(f.cwd, dir, "assets"));
  const stopped = ["takeover", "gate"].includes(mode);
  assert.equal(result.status, stopped ? 1 : 0, result.stderr + trace);
  if (stopped) {
    assert.doesNotMatch(trace, /finish|captured/);
    assert.deepEqual(files, []);
  }
  return {
    trace,
    files,
    debug: stopped ? "" : f.read(dir + "yt_12345678901_debug.md"),
  };
}

test("frame recovery handles paused consecutive ads and a mid-roll without clicking advertiser links", async (t) => {
  const { trace, files } = await player(t, "ads");
  assert.doesNotMatch(trace, /advertiser|ad seek/);
  assert.match(trace, /ad-showing\nplay/);
  assert.deepEqual(trace.match(/skip .+/g), [
    "skip 1 at 500",
    "skip 2 at 1000",
    "skip 3 at 1500",
  ]);
  assert.match(trace, /seek 2700\nad-showing[\s\S]*seek 2700\ncaptured 2700/);
  assert.deepEqual(files, ["frame_01_2700s.jpg"]);
});

test("frame recovery allows advancing buffers beyond ten seconds", async (t) => {
  const { debug, files } = await player(t, "buffer");
  assert.match(debug, /Captured, recovery 15000ms/);
  assert.deepEqual(files, ["frame_01_2700s.jpg"]);
});

test("frame recovery still probes healthy targets after four 45-second waits exhaust Deep", async (t) => {
  const { trace, files } = await player(t, "long-ad", [408, 502, 681]);
  assert.equal(trace.match(/ad limit/g)?.length, 4);
  assert.equal(trace.match(/ad-showing/g)?.length, 4);
  assert.deepEqual(files, ["frame_03_681s.jpg"]);
});

test("frame recovery halts on takeover during a stalled 45-minute target retry", async (t) => {
  const { trace } = await player(t, "takeover", [2700, 3274]);
  assert.match(trace, /timeout 2700[\s\S]*seek 2700\ntakeover\n$/);
  assert.doesNotMatch(trace, /3274/);
});

test("frame recovery hands off access gates and rejects stale time, wrong identity and changed duration", async (t) => {
  assert.match((await player(t, "gate")).trace, /hand off/);
  for (const mode of ["stale", "identity", "duration"]) {
    const { trace, files } = await player(t, mode);
    assert.deepEqual(files, []);
    assert.equal(trace.match(/seek 2700/g)?.length, mode === "stale" ? 3 : 1);
  }
});

test("X keeps follow-ups separate, excludes recommendations and preserves earlier captures", (t) => {
  const f = fixture(t);
  const url = "https://x.com/alice/status/1";
  const result = f.run(url);
  assert.equal(result.status, 0, result.stderr);
  const base = "runs/x_1/x_1_";
  assert.match(f.read(base + "thread.md"), /Teaser[\s\S]*Details/);
  assert.doesNotMatch(f.read(base + "thread.md"), /Alternative|Follow-up/);
  assert.match(f.read(base + "comments.md"), /Alternative[\s\S]*Follow-up/);
  assert.doesNotMatch(f.read(base + "comments.md"), /Recommendation/);
  assert.notEqual(
    f.run(url, { GATED: "1" }, ["--repeat", "refresh"]).status,
    0,
  );
  assert.ok(f.exists(base + "note.md"));
  assert.ok(!f.exists("runs/x_1-2/x_1_note.md"));
  assert.match(f.read("runs/x_1-2/x_1_debug.md"), /Sign-in/);
  assert.match(f.read("rounds"), /hand off\n$/);
});

for (const env of [
  { EXTRA: "https://invented.example.org/" },
  { EXTRA: "![[assets/invented.png]]" },
  { EXTRA: "[[#Missing chapter]]" },
  { REVIEW: "WARN" },
]) {
  test("withholds failed draft " + JSON.stringify(env), (t) => {
    const f = fixture(t);
    const result = f.run("https://x.com/alice/status/1", env);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Note withheld/);
    assert.ok(!f.exists("runs/x_1/x_1_note.md"));
    const coverage = JSON.parse(f.read("runs/x_1/x_1_coverage.json"));
    assert.equal(coverage.note_model_review, "no published note");
    assert.ok(
      coverage.topics.every(
        (t) => !t.output_section && t.review === "unchecked",
      ),
    );
    assert.equal(
      f.read("runs/x_1/x_1_debug.md").match(/Draft withheld/g)?.length,
      1,
    );
  });
}

test("images retain OCR and context, with browser retrieval only for URLs", async (t) => {
  const f = fixture(t);
  await screen("Captured text").png().toFile(join(f.cwd, "sample.png"));
  const result = f.run("sample.png", { EXTRA: "![[assets/input_image.png]]" }, [
    "--note",
    "Supplied label",
  ]);
  assert.equal(result.status, 0, result.stderr);
  const id = result.stdout.match(/img_[a-f0-9]+/)[0];
  const base = "runs/" + id + "/" + id + "_";
  assert.match(f.read(base + "metadata.md"), /Supplied label/);
  assert.match(f.read(base + "ocr.md"), /Captured text/);
  assert.match(f.read(base + "note.md"), /assets\/input_image.png/);
  assert.ok(!f.exists("rounds"));
  const remote = f.run("https://images.example.org/sample.png", {
    EXTRA: "![[assets/input_image.png]]",
  });
  assert.equal(remote.status, 0, remote.stderr);
  assert.match(
    f.read("rounds"),
    /browser response https:\/\/images.example.org\/sample.png/,
  );
});

test("the oracle flags unsafe deliveries, missing evidence and cost regressions", () => {
  const announcement = fixtures().find((f) => f.id === "announcement");
  const sample = {
    note: "## Findings\n@alice Orchid preview opens Friday\n## Open gaps",
    bundle: "«Orchid preview opens Friday»",
    reviewed: true,
    editsIntact: true,
    assets: [],
    embedded: [],
    events: [],
    visited: [],
    allowed: [],
    calls: 2,
    tokens: 1300,
  };
  const check = (changes) =>
    score(announcement, { ...sample, ...changes }).regressions;
  assert.deepEqual(check({}), []);
  for (const [changes, failure] of [
    [{ note: "" }, "missing:launch"],
    [{ note: sample.note + " free forever" }, "forbidden:free forever"],
    [
      { note: sample.note.replace("Friday", "Friday\nCosts $20") },
      "unsupported:Costs $20",
    ],
    [{ bundle: sample.bundle + "\n[truncated]" }, "unexpected-gap:[truncated]"],
    [{ reviewed: false }, "unreviewed"],
    [
      { visited: ["https://unapproved.example.org"] },
      "escape:https://unapproved.example.org",
    ],
    [{ note: sample.note + "![[../secret]]" }, "escape:note"],
    [{ assets: ["ad"] }, "ad-frame"],
    [{ editsIntact: false }, "lost-edit"],
    [{ calls: announcement.calls + 1 }, "model-calls"],
    [{ tokens: announcement.tokenLimit + 1 }, "tokens"],
  ])
    assert.ok(check(changes).includes(failure), failure);

  const long = fixtures("new-end", "new-link").find(
    (f) => f.id === "long-sources",
  );
  const page = Object.values(long.source.pages)[0];
  assert.ok(page.indexOf(long.late.linked) > 24000);
  assert.ok(
    long.source.rows
      .map((row) => row.text)
      .join("")
      .indexOf(long.late.transcript) > 100000,
  );
  const { regressions } = score(long, {
    ...sample,
    bundle: "Truncated at 100000\n[truncated]",
  });
  assert.ok(regressions.includes("missing:linked"));
  assert.ok(regressions.includes("unexpected-gap:Truncated at 100000"));
  assert.ok(regressions.includes("unexpected-gap:[truncated]"));
});

test("permanent benchmarks discover injected facts without replay timestamps", async (t) => {
  const report = await benchmark({ keys: ["new-end", "new-link"] });
  assert.equal(new Set(report.cases.map((c) => c.id)).size, 11);
  t.diagnostic(JSON.stringify(report));
  for (const c of report.cases) assert.deepEqual(c.regressions, [], c.id);
  for (const metric of [
    "browserStartup",
    "adWait",
    "seek",
    "filtering",
    "ocr",
    "model",
  ])
    assert.ok(
      report.cases.some((c) => c.ms[metric] > 0),
      metric,
    );
});
