import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { buildCli, replayEvidence } from "./benchmark.mjs";
import { fixtures, revision } from "./manifest.mjs";

buildCli();

function reconcile({ coverage: c, jobs, outline, directory, readArtifact }) {
  assert.equal(c.run_id, jobs.run);
  assert.deepEqual(c.frames, jobs.frames);
  assert.deepEqual(c.gaps, outline.gaps);
  assert.deepEqual(c.comments, outline.comments);
  assert.equal(c.note_model_review, "pass");
  assert.equal(c.topics.length, outline.sections.length);
  assert.equal(c.retrieved_segments, outline.segments.length);
  assert.equal(
    c.analysed_segments,
    outline.segments.filter((s) => s.analysed).length,
  );
  assert.equal(
    c.caption_rows,
    outline.segments.flatMap((s) => s.timeline ?? []).length,
  );
  for (const [i, t] of c.topics.entries()) {
    const s = outline.sections[i];
    assert.equal(t.section_id, s.section_id);
    assert.equal(t.source, s.source);
    const mapped =
      t.output_section &&
      t.ranges.every((r) => r.analysed) &&
      t.questions.every((q) => !q.open_gap);
    assert.equal(t.review, mapped ? "supported" : "unchecked");
    assert.equal(Boolean(t.no_visual_reason), !t.questions.length);
    assert.deepEqual(
      t.ranges.map((r) => r.segment),
      Array.from(
        { length: s.segments.end - s.segments.start },
        (_, n) => n + s.segments.start,
      ),
    );
    for (const r of t.ranges) {
      const { evidence, analysed, timeline } = outline.segments[r.segment];
      assert.deepEqual(c.source_id, evidence.capture.source_id);
      assert.equal(r.evidence_id, evidence.evidence_id);
      assert.equal(r.analysed, analysed);
      assert.deepEqual(r.caption_times, timeline ?? []);
      assert.deepEqual(evidence.capture.locator.text, {
        start_byte: r.bytes.start,
        end_byte: r.bytes.end,
      });
    }
    for (const step of t.steps) {
      const file = Buffer.from(readArtifact(s.source));
      for (const o of step.originals) {
        assert.ok(t.ranges.some((r) => r.evidence_id === o.evidence_id));
        assert.equal(
          file.subarray(o.bytes.start, o.bytes.end).toString(),
          step.text,
        );
      }
    }
    for (const q of t.questions) {
      assert.equal(q.section_id, t.section_id);
      assert.equal(!!q.open_gap, !q.answer);
      if (!q.answer) continue;
      const { frame, sha256, actual_sec, output_section } = q.answer;
      assert.equal(
        createHash("sha256")
          .update(readFileSync(join(directory, frame)))
          .digest("hex"),
        sha256,
      );
      assert.ok(
        q.attempts.some(
          (a) =>
            a.asset === frame && a.inspected && a.actual_sec === actual_sec,
        ),
      );
      assert.equal(
        !!output_section,
        readArtifact("note").includes("![[" + frame + "]]"),
      );
    }
  }
  const questions = c.topics.flatMap((t) => t.questions);
  const attempts = questions.flatMap((q) => q.attempts);
  assert.equal(attempts.length, jobs.ledger.research.candidates);
  assert.equal(
    attempts.reduce((n, a) => n + a.seeks, 0),
    jobs.frames.attempted,
  );
  assert.equal(
    attempts.filter((a) => a.actual_sec != null).length,
    jobs.frames.captured,
  );
  for (const key of ["filtered", "inspected"])
    assert.equal(attempts.filter((a) => a[key]).length, jobs.frames[key]);
  assert.equal(questions.filter((q) => q.answer).length, c.retained);
  assert.equal(
    questions.filter((q) => q.answer?.output_section).length,
    c.embedded,
  );
}

async function run(t, fixture, check) {
  fixture.keep = process.env.KEEP_COVERAGE === "1";
  fixture.inspect = (data) => {
    reconcile(data);
    if (fixture.keep)
      t.diagnostic(
        fixture.id +
          " · " +
          revision +
          " · " +
          join(data.directory, data.coverage.link_id + "_coverage.md"),
      );
    check(data);
  };
  const result = await replayEvidence(fixture);
  assert.deepEqual(result.regressions, []);
}

for (const readable of [true, false]) {
  test(
    "Git stage one file and " +
      (readable ? "readable" : "unreadable") +
      " conflict",
    async (t) => {
      const fixture = {
        id: readable ? "git-full" : "git-unreadable",
        source: {
          offset: 0.25,
          rows: [
            { seconds: 10, text: "Screen: stage one file", image: "stage" },
            { seconds: 300, text: "Screen: conflict result", image: "result" },
            { seconds: 305, text: "Screen: conflict result", image: "result" },
            { seconds: 600, text: "«Finish the exercise»" },
          ],
        },
        images: {
          stage: "git add hello.txt",
          result: readable ? "both modified: hello.txt" : "No answer",
        },
        required: { stage: "git add hello.txt" },
        visuals: readable ? ["stage", "result"] : ["stage"],
        calls: 10,
        tokenLimit: 9000,
      };
      await run(t, fixture, ({ coverage: c, readArtifact, metrics }) => {
        const md = readArtifact("coverage");
        assert.equal(c.comments.dispositions.length, 30);
        assert.equal(
          new Set(c.comments.dispositions.map((d) => d.id)).size,
          30,
        );
        assert.ok(
          c.gaps.some((g) => g.extraction_limit?.includes("30 visible")),
        );
        assert.equal(c.caption_rows, 4);
        assert.equal(c.analysed_segments, c.retrieved_segments);
        const [stage, result, finish] = c.topics.filter(
          (t) => t.source === "transcript",
        );
        assert.match(stage.questions[0].text, /stage one file/);
        assert.equal(stage.questions[0].answer.actual_sec, 10.25);
        assert.equal(
          stage.questions[0].answer.visible_step,
          "«git add hello.txt»",
        );
        assert.equal(stage.questions[0].answer.output_section, "Findings");
        assert.match(
          md,
          /stage one file[\s\S]*\[10\.25s\]\(assets\/frame_01_10s.jpg\).*git add hello.txt/,
        );
        assert.match(finish.no_visual_reason, /No timed/);
        assert.equal(c.frames.inspected, 2);
        assert.equal(metrics.filter((e) => e.stage === "filtering").length, 2);
        const q = result.questions[0];
        if (readable) {
          assert.equal(q.open_gap, null);
          assert.equal(q.attempts.length, 1);
        } else {
          assert.equal(q.answer, null);
          assert.deepEqual(
            q.attempts.map((a) => [a.inspected, a.filtered]),
            [
              [true, false],
              [false, true],
            ],
          );
          assert.match(
            md,
            /conflict result[\s\S]*no visible answer[\s\S]*filtered[\s\S]*\*\*OPEN\*\*/,
          );
          assert.doesNotMatch(readArtifact("note"), /both modified/);
        }
      });
    },
  );
}

test("missing interval, unanalysed bytes and locally rejected pixels", async (t) => {
  await run(
    t,
    {
      id: "git-partial",
      expectPartial: true,
      source: {
        omitAssessment: 2,
        rows: [
          { seconds: 1, text: "«An unassessed opening»" },
          { seconds: 60, text: "" },
          {
            seconds: 300,
            text: "Screen: conflict result «Conflict demo»",
            image: "blank",
          },
        ],
      },
      images: { blank: " " },
      required: { topic: "Conflict demo" },
      forbidden: ["An unassessed opening"],
      calls: 6,
      tokenLimit: 6000,
    },
    ({ coverage: c, readArtifact, metrics }) => {
      assert.equal(c.retrieved_segments - c.analysed_segments, 1);
      assert.ok(c.gaps.some((g) => g.missing_interval === "00:01:00"));
      assert.ok(c.gaps.some((g) => g.analysis?.segment === 2));
      assert.match(
        readArtifact("coverage"),
        /Segment 2 · bytes \d+\.\.\d+ · OPEN — unanalysed/,
      );
      assert.equal(c.frames.filtered, 1);
      assert.equal(c.frames.inspected, 0);
      assert.equal(
        metrics.filter((e) => ["ocr", "filtering"].includes(e.stage)).length,
        0,
      );
      assert.equal(c.embedded, 0);
    },
  );
});

for (const id of [
  "missing-captions",
  "long-sources",
  "ads-stall",
  "git-replay",
  "exchange",
]) {
  test(id + " reconciles with the evidence ledger", async (t) => {
    const fixture = fixtures().find((f) => f.id === id);
    await run(t, fixture, ({ coverage: c, readArtifact }) => {
      if (id === "missing-captions") {
        assert.equal(c.transcript, "absent");
        assert.equal(c.caption_rows, 0);
        assert.equal(c.frames.attempted, 0);
        assert.ok(!c.topics.some((t) => t.source === "transcript"));
        assert.match(readArtifact("coverage"), /Transcript absent/);
      }
      if (id === "long-sources") {
        for (const fact of Object.values(fixture.late)) {
          assert.ok(
            c.topics.flatMap((t) => t.steps).some((s) => s.text.includes(fact)),
          );
          assert.ok(readArtifact("coverage").includes(fact));
        }
      }
      if (id === "ads-stall")
        assert.ok(
          c.topics
            .flatMap((t) => t.questions)
            .some(
              (q) =>
                q.open_gap &&
                q.attempts.some((a) => a.seeks > 1 && !a.inspected),
            ),
        );
      if (id === "git-replay") assert.equal(c.caption_rows, 581);
    });
  });
}
