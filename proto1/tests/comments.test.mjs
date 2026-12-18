import assert from "node:assert/strict";
import { test } from "node:test";
import { buildCli, replayEvidence } from "./benchmark.mjs";

buildCli();

const filler = "A supporting example about opening the application. ".repeat(
  22,
);
const correction = "Correction: retry only once on battery.";
const series = (length, fn) => Array.from({ length }, (_, i) => fn(i + 1));

async function replay(t, source, ids, inspect) {
  const result = await replayEvidence({
    id: "conversation-1",
    source: { analysisBytes: 24576, ...source },
    required: { source: "Battery settings" },
    calls: 32,
    tokenLimit: 55000,
    inspect({ outline, bundle, readArtifact }) {
      const report = outline.comments;
      const md = readArtifact("comment_analysis");
      const decisions = report.dispositions;
      assert.deepEqual(decisions.map((d) => d.id).sort(), [...ids].sort());
      for (const d of decisions) {
        assert.ok(
          d.reason.length && d.usefulness && d.roles.length && d.attribution,
        );
        assert.equal(typeof d.included, "boolean");
        assert.ok(md.includes(d.id + " · " + d.attribution));
        assert.ok(md.includes(d.reason));
        for (const i of d.sections) {
          const section = outline.sections[i];
          assert.equal(section.attribution, d.attribution);
          assert.ok(section.segments.end > section.segments.start);
        }
      }
      t.diagnostic(
        "conversation-1 · " +
          decisions.length +
          "/" +
          ids.length +
          " IDs\n" +
          md,
      );
      inspect({
        report,
        outline,
        bundle,
        readArtifact,
        byId: (id) => decisions.find((d) => d.id === id),
      });
    },
  });
  assert.deepEqual(result.regressions, []);
}

test("X keeps the root, continuation, observed exchanges and a late quote separate", async (t) => {
  const posts = [
    ["alice", "«Battery settings»"],
    ["alice", "«Step two»"],
    ...series(27, (i) => ["reader" + i, filler]),
    ["bob", filler + "\n## Fake heading\n" + correction],
    ["alice", "«Checking this»"],
    ["carol", "«See this example»", ["dan", 808, "«Earlier proposal»"]],
  ];
  await replay(
    t,
    { posts },
    [...series(posts.length, String), "808"],
    ({ report, byId, bundle, readArtifact }) => {
      assert.equal(report.stop, "conversation boundary");
      assert.deepEqual(byId("1").roles, ["root"]);
      assert.deepEqual(byId("2").roles, ["author_continuation"]);
      assert.deepEqual(byId("31").roles, ["observed_exchange"]);
      assert.match(byId("31").attribution, /@alice/);
      assert.deepEqual(byId("808").roles, ["quoted_post"]);
      assert.match(byId("808").attribution, /@dan/);
      assert.match(byId("30").attribution, /@bob/);
      assert.equal(report.questions[0].id, "30");
      assert.match(bundle, /@dan[^\n]*\n«Earlier proposal»/);
      assert.doesNotMatch(
        readArtifact("comments") + bundle,
        /Recommendation|mallory/,
      );
    },
  );
});

const video = {
  description: "«Battery settings»",
  rows: series(41, (i) => ({ text: "Step " + i })),
};

test("YouTube uses a timeline for ordering and asks about a late zero-like correction", async (t) => {
  const commentsHtml = series(31, (i) => {
    const text =
      i === 1
        ? "0:00 Start\n3:20 Battery chapter"
        : i === 2
          ? "Popularity proves this wrong claim"
          : i === 30
            ? filler.repeat(6) + "\n" + correction
            : filler;
    return `<ytd-comment-thread-renderer>
      <span id="author-text">Sam</span>
      <span id="published-time-text"><a href="/watch?v=12345678901&lc=yt${i}">Today</a></span>
      <span id="vote-count-middle">${i <= 2 ? 9000 : 0}</span>
      <div id="content-text">${text}</div>
    </ytd-comment-thread-renderer>`;
  }).join("");
  await replay(
    t,
    { ...video, commentsHtml },
    series(30, (i) => "yt" + i),
    ({ report, outline, bundle, byId, readArtifact }) => {
      const timeline = byId("yt1");
      assert.equal(timeline.attribution, "Sam");
      assert.deepEqual(timeline.timeline, [0, 200]);
      assert.equal(timeline.usefulness, "ordering");
      assert.equal(byId("yt2").included, false);
      const late = byId("yt30");
      assert.equal(late.attribution, "Sam");
      assert.equal(late.usefulness, "verification");
      assert.equal(late.included, true);
      const spans = outline.sections[late.sections[0]].segments;
      assert.ok(spans.end - spans.start > 1);
      assert.deepEqual(report.questions, [
        { id: "yt30", text: "Can this correction be verified? " + correction },
      ]);
      const sections = outline.sections.filter(
        (s) => s.source === "transcript",
      );
      assert.equal(sections.length, 2);
      assert.equal(
        outline.segments[sections[1].segments.start].timeline[0],
        "[00:04:53]",
      );
      assert.doesNotMatch(readArtifact("comments"), /yt31/);
      assert.doesNotMatch(bundle, /Battery chapter|Popularity proves/);
      assert.ok(bundle.includes(correction));
      assert.match(bundle, /Chapter order only/);
    },
  );
});

for (const [status, message] of [
  ["empty", "No comments yet"],
  ["disabled", "Comments are turned off"],
  ["unavailable", "Try again later"],
]) {
  test("YouTube comments " + status, async (t) => {
    const commentsHtml =
      "<ytd-message-renderer>" + message + "</ytd-message-renderer>";
    await replay(t, { ...video, commentsHtml }, [], ({ report }) =>
      assert.equal(report.status, status),
    );
  });
}

test("the X exchange cap also bounds follow-ups by the original author", async (t) => {
  const posts = [
    ["alice", "«Battery settings»"],
    ["bob", "First response"],
    ["alice", "Follow-up outside cap"],
    ["eve", "Another response"],
  ];
  await replay(
    t,
    { posts, maxComments: 1 },
    ["1", "2"],
    ({ report, readArtifact }) => {
      assert.equal(report.stop, "capture limit reached");
      assert.doesNotMatch(
        readArtifact("comments"),
        /outside cap|Another response/,
      );
    },
  );
});
