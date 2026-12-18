// repeat-1 · disposable roots, no provider or browser access.
import assert from "node:assert/strict";
import { test } from "node:test";
import { spawnSync } from "node:child_process";
import {
  appendFileSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildCli, replayEvidence } from "./benchmark.mjs";
import { fixtures } from "./manifest.mjs";
import { cli, localConfig, setupRoot } from "./root-fixture.mjs";
import { codexFixture } from "./codex-fixture.mjs";
import { sha } from "./archive-fixture.mjs";

buildCli();
const post = "https://x.com/alice/status/1";
const alias = "https://mobile.twitter.com/other/status/1?s=20";
const docs = "https://docs.example.org/manual";
const missing = "https://docs.example.org/install";
const read = (p) => readFileSync(p, "utf8");
const json = (p) => JSON.parse(read(p));
const result = (out) => JSON.parse(out.trim().split("\n").at(-1));

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "repeat-1-"));
  const root = setupRoot(cwd);
  if (process.env.KEEP_REPEAT) t.diagnostic("Synthetic root " + root);
  else t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const env = {
    ...localConfig(cwd),
    PATH: cwd,
    NODE: process.execPath,
    TESTS: import.meta.dirname,
    BENCHMARK: "1",
  };
  const put = (name, data) =>
    writeFileSync(join(cwd, name), data, { mode: 0o700 });
  put(
    "ego-browser",
    '#!/bin/sh\nexec "$NODE" "$TESTS/browser-fixture.mjs" ego-browser "$@"\n',
  );
  put(
    "codex",
    codexFixture(
      `
prompt=$( /bin/cat )
printf '%s\\n' "$prompt" >> prompts
case "$prompt" in
  *"Review one section"*) echo review >> calls; if [ -e reject ]; then echo INVALID; exit 0; fi ;;
  *"Plan beginner lesson"*) echo plan >> calls; echo '{"example":"","setup":"","sections":[{"objective":"First","refs":[0,1,2,3,4,5,6,7,8]},{"objective":"Second","refs":[9,10,11,12,13,14,15,16]}]}'; exit 0 ;;
  *"Draft ONE"*) echo write >> calls; if [ -e edit-during-write ]; then echo "private reader update" >> "Synthetic vault/Shared team/Lezioni 📚/XBook/Knowledge/Moved.md"; fi ;;
  *"Analyse evidence segments"*) echo analyse >> calls ;;
  *"disciplined research planner"*) echo plan >> calls ;;
  *) echo unexpected >> calls; exit 1 ;;
esac
printf '%s' "$prompt" | "$NODE" "$TESTS/benchmark-model.mjs" codex "$@"`,
      { NODE: process.execPath, TESTS: import.meta.dirname },
    ),
  );
  const invoke = (args, status = 0, input = "") => {
    const r = spawnSync(cli, args, {
      cwd,
      env,
      input,
      encoding: "utf8",
      timeout: 20000,
    });
    assert.equal(r.status, status, r.stdout + r.stderr);
    return status ? r.stderr : r.stdout;
  };
  const reset = () => {
    for (const file of ["rounds", "calls", "prompts"]) put(file, "");
  };
  const expect = (pages, models) => {
    const rounds = read(join(cwd, "rounds")).split("\n").filter(Boolean);
    const calls = read(join(cwd, "calls")).split("\n").filter(Boolean);
    t.diagnostic(JSON.stringify({ pages: rounds, calls }));
    assert.deepEqual(
      rounds.filter((x) => x.startsWith("http")),
      pages,
    );
    if (!pages.length) assert.deepEqual(rounds, []);
    assert.deepEqual(calls, models);
    assert.doesNotMatch(read(join(cwd, "prompts")), /private reader/);
    reset();
  };
  const source = (recovered = false) =>
    put(
      "source.json",
      JSON.stringify({
        posts: [["alice", "«Start here» " + docs + " " + missing]],
        pages: {
          [docs]: "«Keep the manual»",
          [missing]: recovered ? "«Recovered installation»" : "",
        },
      }),
    );
  const run = (name) => join(cwd, "runs", name);
  const archives = () =>
    readdirSync(join(root, "Research"), { recursive: true })
      .filter((p) => p.endsWith("_archive.json"))
      .map((p) => json(join(root, "Research", p)));
  const repeat = (action, ...flags) =>
    invoke(["run", "--repeat", action, ...flags, alias]);
  return {
    cwd,
    root,
    source,
    invoke,
    reset,
    expect,
    run,
    repeat,
    archives,
    put,
  };
}

function hashes(dir) {
  return Object.fromEntries(
    readdirSync(dir, { recursive: true })
      .filter((p) => statSync(join(dir, p)).isFile())
      .map((p) => [p, sha(readFileSync(join(dir, p)))]),
  );
}

test("repeat-1 · explicit actions, moved lesson, targeted recovery, dates and immutable history", (t) => {
  const f = fixture(t);
  const { root, cwd, run, invoke, repeat, expect } = f;
  f.source();
  invoke(["run", post]);
  const a = result(invoke(["publish", "x_1"]));
  const moved = join(root, "Knowledge", "Moved.md");
  renameSync(join(cwd, "Synthetic vault", a.note), moved);
  const tail = "\r\n## My questions\r\nprivate reader edits  ";
  appendFileSync(moved, tail);
  const settings = read(join(root, "Configuration", "preferences.json"));
  const original = hashes(run("x_1"));
  const history = hashes(join(root, "Research"));
  const initial = f.archives()[0];
  const before = json(join(run("x_1"), "x_1_outline.json"));
  assert.equal(before.research[1].resolved_url, null);
  f.reset();
  assert.match(invoke(["run", alias], 1), /Choose --repeat/);
  assert.match(repeat("open"), /Knowledge\/Moved.md/);
  assert.match(
    invoke(["tui", alias], 0, "\nopen\n\nq\n"),
    /Obsidian note: .*Moved.md/,
  );
  expect([], []);
  assert.deepEqual(readdirSync(join(cwd, "runs")), ["x_1"]);
  const b = result(repeat("improve", "--goal", "one run only"));
  assert.equal(b.status, "committed");
  assert.notEqual(b.revision, a.revision);
  assert.equal(b.lesson_id, a.lesson_id);
  assert.match(read(join(cwd, "prompts")), /one run only/);
  expect([], ["write", "review"]);
  const improved = f
    .archives()
    .find((x) => x.revision.revision_id === b.revision);
  assert.equal(improved.source.captured_at, initial.source.captured_at);
  assert.deepEqual(json(join(run("x_1-2"), "x_1_outline.json")), before);
  f.source(true);
  const c = result(repeat("retry"));
  assert.equal(c.status, "committed");
  assert.doesNotMatch(read(join(cwd, "prompts")), /one run only/);
  expect([missing], ["analyse", "write", "review"]);
  const updated = json(join(run("x_1-3"), "x_1_outline.json"));
  assert.deepEqual(updated.research[0], before.research[0]);
  assert.deepEqual(
    updated.segments.slice(0, before.segments.length),
    before.segments,
  );
  assert.match(read(moved), /Recovered installation/);
  const changed = json(join(cwd, "source.json"));
  changed.posts = [["alice", "«New origin» " + docs]];
  f.put("source.json", JSON.stringify(changed));
  const d = result(invoke(["run", "--repeat", "refresh", post]));
  assert.equal(d.status, "committed");
  expect(
    [post, docs, missing],
    ["analyse", "plan", "analyse", "analyse", "write", "review"],
  );
  assert.ok(
    f.archives().find((x) => x.revision.revision_id === d.revision).source
      .captured_at > initial.source.captured_at,
  );
  const existing = read(moved);
  assert.match(existing, /New origin/);
  assert.ok(existing.endsWith(tail));
  const e = result(repeat("separate"));
  assert.equal(e.status, "committed");
  assert.notEqual(e.lesson_id, d.lesson_id);
  assert.notEqual(e.revision, d.revision);
  assert.doesNotMatch(
    read(join(cwd, "Synthetic vault", e.note)),
    /private reader/,
  );
  assert.equal(read(moved), existing);
  expect([], ["write", "review"]);
  assert.match(invoke(["run", post], 1), /Choose --lesson/);
  assert.match(repeat("open", "--lesson", a.lesson_id), /Moved.md/);
  expect([], []);
  assert.deepEqual(hashes(run("x_1")), original);
  for (const [name, hash] of Object.entries(history))
    assert.equal(sha(readFileSync(join(root, "Research", name))), hash);
  assert.equal(read(join(root, "Configuration", "preferences.json")), settings);
  assert.equal(f.archives().length, 5);
  f.put("edit-during-write", "");
  assert.equal(
    result(repeat("improve", "--lesson", a.lesson_id)).status,
    "proposal",
  );
  assert.equal(read(moved), existing + "private reader update\n");
  expect([], ["write", "review"]);
  t.diagnostic(
    JSON.stringify({
      revisions: [a, b, c, d, e].map((r) => r.revision),
      checked: initial.source.captured_at,
    }),
  );
});

test("repeat-1 · changed draft, withheld review and damaged evidence fail safely", (t) => {
  const f = fixture(t);
  f.source(true);
  f.invoke(["run", post]);
  const a = result(f.invoke(["publish", "x_1"]));
  const note = join(f.cwd, "Synthetic vault", a.note);
  appendFileSync(note, "private reader change");
  const original = read(note);
  f.reset();
  f.put("reject", "");
  assert.match(f.invoke(["run", "--repeat", "improve", alias], 1), /withheld/);
  f.expect([], ["write", "review"]);
  rmSync(join(f.cwd, "reject"));
  const proposal = result(f.repeat("improve"));
  assert.equal(proposal.status, "proposal");
  assert.match(proposal.note, /Research/);
  f.expect([], ["write", "review"]);
  appendFileSync(join(f.run("x_1"), "x_1_thread.md"), "damage");
  assert.match(
    f.invoke(["run", "--repeat", "improve", post], 1),
    /Evidence changed/,
  );
  f.expect([], []);
  assert.equal(read(note), original);
  assert.equal(f.archives().length, 1);
});

test("repeat-1 · missing analysis reuses the first section and its review", (t) => {
  const f = fixture(t);
  const video = "https://youtu.be/12345678901";
  const id = "yt_12345678901";
  const source = {
    rows: [
      {
        seconds: 1,
        text: Array.from({ length: 9 }, (_, i) => "«Point " + i + "»").join(
          " ",
        ),
      },
      {
        seconds: 130,
        text: Array.from(
          { length: 8 },
          (_, i) => "«Point " + (i + 9) + "»",
        ).join(" "),
      },
      { seconds: 260, text: "«Late fact»" },
    ],
    omitAssessment: 4,
  };
  f.put("source.json", JSON.stringify(source));
  f.invoke([
    "run",
    "--max-links",
    "0",
    "--max-frames",
    "0",
    "--max-comments",
    "0",
    video,
  ]);
  const draft = (n) => json(join(f.run(id + n), id + "_draft.json"));
  const before = draft("");
  assert.equal(before.sections.length, 2);
  assert.match(before.sections[1].section.gaps.join(" "), /Segment 4/);
  f.reset();
  delete source.omitAssessment;
  f.put("source.json", JSON.stringify(source));
  const retry = [
    "run",
    "--repeat",
    "retry",
    "https://www.youtube.com/shorts/12345678901",
  ];
  f.invoke(retry);
  assert.doesNotMatch(read(join(f.cwd, "prompts")), /«Point 0»/);
  f.expect([], ["analyse", "write", "review"]);
  const after = draft("-2");
  assert.equal(before.sections[0].prose, after.sections[0].prose);
  assert.deepEqual(
    before.sections[0].required_claims,
    after.sections[0].required_claims,
  );
  assert.match(after.sections[1].prose, /Late fact/);
  assert.notEqual(after.revision_id, before.revision_id);
  assert.match(f.invoke(retry), /No recovered gaps/);
  f.expect([], []);
});

test("repeat-1 · retry missing captions without reanalysing description or comments", (t) => {
  const f = fixture(t);
  const video = "https://youtu.be/12345678901";
  const source = { description: "«Important original instructions»", rows: [] };
  f.put("source.json", JSON.stringify(source));
  f.invoke(["run", "--max-frames", "0", video]);
  f.reset();
  source.rows.push({ seconds: 20, text: "«Caption now available»" });
  f.put("source.json", JSON.stringify(source));
  f.invoke(["run", "--repeat", "retry", video]);
  f.expect(
    ["https://www.youtube.com/watch?v=12345678901"],
    ["analyse", "write", "review"],
  );
  const note = read(join(f.run("yt_12345678901-2"), "yt_12345678901_note.md"));
  assert.match(note, /Caption now available/);
  assert.doesNotMatch(note, /Transcript unavailable/);
});

test("repeat-1 · missing linked analysis reads saved bytes, preserving retrieval date", (t) => {
  const f = fixture(t);
  const source = {
    posts: [["alice", "«Begin» " + docs]],
    pages: { [docs]: "«Use this manual»" },
  };
  f.put("source.json", JSON.stringify({ ...source, omitAssessment: 2 }));
  f.invoke(["run", post]);
  const before = json(join(f.run("x_1"), "x_1_outline.json"));
  assert.ok(before.gaps.some((g) => g.analysis?.segment === 2));
  f.reset();
  f.put("source.json", JSON.stringify(source));
  f.repeat("retry");
  f.expect([], ["analyse", "write", "review"]);
  const after = json(join(f.run("x_1-2"), "x_1_outline.json"));
  assert.equal(after.research[0].retrieved_on, before.research[0].retrieved_on);
  assert.match(read(join(f.run("x_1-2"), "x_1_note.md")), /Use this manual/);
});

for (const name of ["ads-stall", "architecture"]) {
  test("repeat-1 · " + name + " preserves captured assets", async (t) => {
    const sample = fixtures().find((f) => f.id === name);
    sample.keep = true;
    let cwd;
    sample.inspect = ({ directory }) => {
      cwd = join(directory, "../..");
    };
    const replay = await replayEvidence(sample);
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
    assert.deepEqual(replay.regressions, []);
    const dir = readdirSync(join(cwd, "runs"))[0];
    const old = join(cwd, "runs", dir);
    const call = (...args) => {
      const r = spawnSync(cli, args, {
        cwd,
        encoding: "utf8",
        timeout: 20000,
        env: {
          ...localConfig(cwd),
          PATH: cwd,
          NODE: process.execPath,
          TESTS: import.meta.dirname,
          BENCHMARK: "1",
        },
      });
      assert.equal(r.status, 0, r.stdout + r.stderr);
      return result(r.stdout);
    };
    const initial = call("publish", dir);
    const original = hashes(old);
    const trace = join(cwd, "rounds");
    writeFileSync(trace, "");
    const frame = name === "ads-stall";
    if (frame) {
      sample.source.ads = false;
      sample.source.rows[1].image = "restored";
      writeFileSync(join(cwd, "source.json"), JSON.stringify(sample.source));
    } else {
      renameSync(join(cwd, "diagram.png"), join(cwd, "alias.png"));
    }
    const action = call(
      "run",
      "--repeat",
      frame ? "retry" : "improve",
      frame ? "https://youtu.be/12345678901" : "alias.png",
    );
    assert.equal(action.status, "committed");
    assert.equal(action.lesson_id, initial.lesson_id);
    assert.notEqual(action.revision, initial.revision);
    const note = read(join(cwd, "Synthetic vault", action.note));
    if (frame) {
      assert.deepEqual(read(trace).match(/^seek \d+$/gm), [
        "seek " + sample.source.rows[1].seconds,
      ]);
      assert.match(note, /Offline player/);
      assert.doesNotMatch(note, /extraction failed/);
    } else {
      assert.equal(read(trace), "");
      assert.match(note, /Gateway -> Queue -> Worker/);
    }
    assert.deepEqual(hashes(old), original);
  });
}
