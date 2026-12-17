import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  existsSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
const cargo = process.env.CARGO || "cargo";
execFileSync(cargo, ["build", "--locked", "--quiet"], { cwd: root });
const binary = join(root, "target/debug/proto1");

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  writeFileSync(join(cwd, "Cargo.toml"), "");
  writeFileSync(join(cwd, "ego-browser"), '#!/bin/sh\nexec node "$FIXTURE"\n', {
    mode: 0o700,
  });
  writeFileSync(
    join(cwd, "codex"),
    String.raw`#!/bin/sh
prompt=$(cat)
case "$prompt" in
  *"inspecting a real bookmarked image"*)
    echo '{"visual_description":"Source image","cleaned_text":"Captured text"}' ;;
  *"disciplined research planner"*)
    echo '{"pursue":[{"url":"https://invented.example.org","reason":"","what_to_extract":""},{"url":"https://docs.example.org/guide","reason":"Documentation","what_to_extract":"Details"}],"skip":[],"reasoning_summary":"Read the guide."}' ;;
  *"Check the entire note"*)
    echo "VERDICT: $REVIEW" ;;
  *"Obsidian note"*)
    printf '%s\n' '---' 'title: Example' '---' '# Test' '> [!summary]' '> - Example' '## Source' "$EXTRA" ;;
  *) exit 1 ;;
esac
`,
    { mode: 0o700 },
  );
  writeFileSync(join(cwd, "tesseract"), "#!/bin/sh\necho header\n", {
    mode: 0o700,
  });
  return {
    cwd,
    run(url, env = {}, options = []) {
      return spawnSync(binary, ["run", "--max-frames", "0", ...options, url], {
        encoding: "utf8",
        cwd,
        env: {
          REVIEW: "PASS",
          PATH: cwd + ":" + process.env.PATH,
          FIXTURE: join(import.meta.dirname, "browser-fixture.mjs"),
          ...env,
        },
      });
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
  assert.notEqual(f.run(url, { GATED: "1" }).status, 0);
  assert.ok(f.exists(base + "note.md"));
  assert.ok(!f.exists("runs/x_1-2/x_1_note.md"));
  assert.match(f.read("runs/x_1-2/x_1_debug.md"), /Sign-in/);
  assert.match(f.read("rounds"), /hand off\n$/);
});

for (const env of [
  { EXTRA: "https://invented.example.org/" },
  { EXTRA: "![[assets/invented.png]]" },
  { REVIEW: "WARN" },
]) {
  test("withholds failed draft " + JSON.stringify(env), (t) => {
    const f = fixture(t);
    const result = f.run("https://x.com/alice/status/1", env);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Note withheld/);
    assert.ok(!f.exists("runs/x_1/x_1_note.md"));
    assert.equal(
      f.read("runs/x_1/x_1_debug.md").match(/Draft withheld/g)?.length,
      2,
    );
  });
}

test("images retain OCR and context, with browser retrieval only for URLs", (t) => {
  const f = fixture(t);
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
    "base64",
  );
  writeFileSync(join(f.cwd, "sample.png"), png);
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
    /browser fetch https:\/\/images.example.org\/sample.png/,
  );
});
