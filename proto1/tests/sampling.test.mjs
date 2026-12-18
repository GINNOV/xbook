import { test } from "node:test";
import assert from "node:assert/strict";
import { buildCli, replayEvidence } from "./benchmark.mjs";
import { fixtures, revision } from "./manifest.mjs";

buildCli();

const cue = (seconds, text, image) => ({
  seconds,
  text: "Screen: " + text,
  image,
});

async function sample(t, source, images, visuals, inspect) {
  const result = await replayEvidence({
    id: "sampling",
    source,
    images,
    visuals,
    required: {},
    calls: 16,
    tokenLimit: 16000,
    inspect({ jobs, readArtifact, outline }) {
      const report = readArtifact("visuals");
      const vision = jobs.ledger.attempts.reduce(
        (n, a) => n + a.request.images,
        0,
      );
      const { candidates, kept } = jobs.ledger.research;
      t.diagnostic(
        revision +
          " · " +
          JSON.stringify({
            candidates,
            vision,
            kept: Object.values(kept),
            frames: jobs.frames,
          }) +
          "\n" +
          report.split("## Visual questions")[1],
      );
      inspect({
        report,
        frames: jobs.frames,
        vision,
        candidates,
        kept: Object.values(kept),
        readArtifact,
        outline,
      });
    },
  });
  assert.deepEqual(result.regressions, []);
  return result.events.filter((e) => e.startsWith("seek "));
}

test("unseeded final-third question beyond both transcript cutoffs", async (t) => {
  const fixture = fixtures().find((f) => f.id === "long-sources");
  assert.ok(!fixture.source.replay);
  fixture.source.offset = 0.25;
  fixture.source.maxFrames = 1;
  fixture.source.rows[1].text = "Screen: welcome panel";
  fixture.source.rows.at(-1).text = "Topic: " + fixture.source.rows.at(-1).text;
  fixture.inspect = ({ readArtifact, jobs }) => {
    const report = readArtifact("visuals");
    t.diagnostic(revision + "\n" + report);
    assert.ok(
      readArtifact("transcript").indexOf("Screen: final setting") > 100000,
    );
    const time = fixture.source.rows.at(-1).seconds;
    assert.ok(time > (4110 * 2) / 3);
    assert.ok(
      report.includes("target " + time + "s, actual " + (time + 0.25) + "s"),
    );
    assert.match(report, /welcome panel.*skipped — candidate limit/);
    assert.match(report, /### Topic 2/);
    assert.match(report, /final setting.*\? — answered/);
    const manifest = JSON.parse(
      readArtifact("image_sources").split("```json")[1].split("```")[0],
    );
    assert.equal(manifest.images[0].timestamp_sec, time + 0.25);
    assert.equal(jobs.ledger.research.candidates, 1);
  };
  const result = await replayEvidence(fixture);
  assert.deepEqual(result.regressions, []);
  assert.deepEqual(result.embedded, ["recovery"]);
});

test("more chapters than slots reserves late evidence and lists omissions", async (t) => {
  const rows = [10, 300, 600, 900, 3800].map((s, i) =>
    cue(s, "step " + i, "step" + i),
  );
  const images = Object.fromEntries(rows.map((r) => [r.image, r.image]));
  const seeks = await sample(
    t,
    { rows, maxFrames: 2 },
    images,
    ["step0", "step4"],
    ({ report, candidates, vision }) => {
      assert.equal(candidates, 2);
      assert.equal(vision, 2);
      assert.equal(report.match(/skipped — candidate limit/g).length, 3);
    },
  );
  assert.deepEqual(seeks, ["seek 3800", "seek 10"]);
});

test("comment chapters interleave retries and stop repeats only for their own topic", async (t) => {
  const rows = [
    cue(10, "setup", "empty"),
    cue(20, "setup", "empty"),
    cue(30, "setup", "empty"),
    cue(40, "setup", "never"),
    cue(60, "result", "repeat"),
    cue(70, "result", "speaker"),
    cue(80, "result", "done"),
    cue(90, "result", "never"),
  ];
  const commentsHtml =
    '<ytd-comment-thread-renderer><div id="content-text">0:00 Setup\n1:00 Verify</div></ytd-comment-thread-renderer>';
  const seeks = await sample(
    t,
    { rows, commentsHtml, maxFrames: 8 },
    {
      empty: "No answer",
      repeat: "Repeat",
      speaker: "Talking head",
      done: "Final result",
      never: "Unneeded",
    },
    ["done"],
    ({ report, frames, vision, candidates, kept, outline }) => {
      assert.deepEqual(outline.comments.dispositions[0].timeline, [0, 60]);
      assert.match(
        report,
        /setup.*unanswered — two consecutive redundant candidates/,
      );
      assert.match(report, /result.*— answered/);
      assert.match(report, /no visible answer/);
      assert.deepEqual(
        [frames.attempted, frames.captured, frames.filtered, frames.inspected],
        [6, 6, 2, 4],
      );
      assert.deepEqual([candidates, vision, kept], [6, 4, [1]]);
    },
  );
  assert.deepEqual(
    seeks,
    [10, 60, 20, 70, 30, 80].map((s) => "seek " + s),
  );
});

for (const [profile, cap] of [
  ["quick", 1],
  ["deep", 2],
  ["comprehensive", 4],
]) {
  test(profile + " stops at its per-topic retention limit", async (t) => {
    const rows = Array.from({ length: 5 }, (_, i) =>
      cue(10 + i, "setting " + i, "panel" + i),
    );
    const images = Object.fromEntries(
      rows.map((r) => [r.image, "Setting " + r.image]),
    );
    await sample(
      t,
      { rows, profile },
      images,
      Object.keys(images).slice(0, cap),
      ({ report, vision, kept, candidates }) => {
        assert.match(report, /skipped — topic limit/);
        assert.deepEqual([vision, kept, candidates], [cap, [cap], cap]);
      },
    );
  });
}

test("Quick reserves late vision even with eight candidate slots", async (t) => {
  const rows = [10, 300, 700, 1200, 1700, 2200, 2700, 3800].map((s, i) =>
    cue(s, "step " + i, "panel" + i),
  );
  const images = Object.fromEntries(
    rows.map((r) => [r.image, "Setting " + r.image]),
  );
  const seeks = await sample(
    t,
    { rows, profile: "quick", maxFrames: 8 },
    images,
    ["panel7", "panel0", "panel4", "panel6"],
    ({ report, candidates, vision, kept }) => {
      assert.equal(report.match(/skipped — vision limit/g).length, 4);
      assert.deepEqual([vision, candidates, kept], [4, 4, [1, 1, 1, 1]]);
    },
  );
  assert.equal(seeks[0], "seek 3800");
});

test("zero candidate cap reports both unmet and nonvisual topics", async (t) => {
  const rows = [{ seconds: 20, text: "«Welcome»" }, cue(300, "branch settings")];
  const seeks = await sample(
    t,
    { rows, maxFrames: 0 },
    {},
    [],
    ({ report, vision, candidates }) => {
      assert.match(report, /No visual needed/);
      assert.match(report, /branch settings.*skipped — candidate limit/);
      assert.deepEqual([vision, candidates], [0, 0]);
    },
  );
  assert.deepEqual(seeks, []);
});
