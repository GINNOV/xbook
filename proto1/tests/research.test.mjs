import assert from "node:assert/strict";
import { test } from "node:test";
import { buildCli, replayEvidence } from "./benchmark.mjs";
import { revision } from "./manifest.mjs";

buildCli();
const docs = "https://docs.example.org/";
const bookmark = "https://x.com/alice/status/1";
const media = "https://images.example.org/sample.png";

async function run(t, roots, pages, options, expected, check) {
  const result = await replayEvidence({
    id: "research",
    keep: process.env.KEEP_RESEARCH === "1",
    source: {
      posts: [["alice", "«Run orchid old» " + roots.join(" ")]],
      pages,
      maxLinks: 8,
      profile: "deep",
      ...options,
    },
    required: { original: "Run orchid old" },
    visuals: options.media ? ["sample"] : [],
    calls: 13,
    tokenLimit: 20000,
    inspect({
      rounds,
      coverage,
      outline,
      jobs,
      readArtifact,
      directory,
      bundle,
    }) {
      const visits = coverage.research;
      const calls = rounds.filter((line) => line.startsWith("https://"));
      t.diagnostic(
        JSON.stringify({
          revision,
          calls,
          visits,
          directory: process.env.KEEP_RESEARCH ? directory : undefined,
        }),
      );
      assert.deepEqual(calls, [bookmark, ...expected]);
      assert.deepEqual(visits, outline.research);
      const buffer = Buffer.from(readArtifact("linked_resources"));
      for (const visit of visits) {
        assert.match(visit.retrieved_on, /^\d{4}-\d\d-\d\d$/);
        assert.equal(visit.audience, "beginner");
        for (const { quote, evidence } of visit.evidence) {
          const { start, end } = evidence.bytes;
          assert.equal(buffer.subarray(start, end).toString(), quote);
          const segment = outline.segments.find(
            (s) => s.evidence.evidence_id === evidence.evidence_id,
          );
          assert.ok(segment?.analysed);
          if (visit.parent) {
            const lead = visits[visit.parent - 1].evidence.find(
              (c) => c.decision === "follow",
            );
            assert.equal(
              segment.evidence.capture.parent,
              lead.evidence.evidence_id,
            );
          }
        }
      }
      check(visits, jobs.ledger.research, bundle, readArtifact("note"));
    },
  });
  assert.deepEqual(result.regressions, []);
}

test("README follows its setup question once, attributes media and closes depth three", async (t) => {
  const repo = "https://github.com/example/orchid",
    install = repo + "/blob/main/INSTALL.md",
    third = repo + "/blob/main/ADVANCED.md";
  await run(
    t,
    [repo],
    {
      [repo]:
        '«Read the setup instructions» <a href="/example/orchid/blob/main/INSTALL.md">Install</a><details><a href="/private">Hidden</a></details>',
      [install]:
        '«See instructions» <a href="/example/orchid/blob/main/ADVANCED.md">Advanced</a> <img src="' +
        media +
        '">',
      [third]: "«Never opened»",
    },
    { media: true },
    [repo, install, media],
    (visits, ledger, bundle) => {
      assert.deepEqual(
        visits.map((v) => [v.id, v.parent, v.depth, v.stop]),
        [
          [1, 0, 1, "follow"],
          [2, 1, 2, "depth limit"],
        ],
      );
      assert.equal(visits[0].question, visits[1].question);
      assert.equal(ledger.pages, 2);
      assert.equal(ledger.candidates, 1);
      const [image] = visits[1].media;
      assert.ok(image.bytes > 0 && image.elapsed_ms > 0);
      assert.match(image.asset, /link_2_1/);
      assert.doesNotMatch(bundle, /Never opened|private/);
    },
  );
});

for (const profile of ["deep", "quick"]) {
  test(
    profile + " shares page charges across failures, branches and retries",
    async (t) => {
      const roots = Array.from({ length: 8 }, (_, i) => docs + "p" + i);
      const child = docs + "child";
      const pages = Object.fromEntries(
        roots.map((url) => [url, "«Ordinary instructions»"]),
      );
      pages[roots[0]] = "«Read the setup instructions» " + child;
      pages[child] = "«Run orchid init --local»";
      const deep = profile === "deep";
      const expected = deep
        ? [roots[0], child, roots[1], roots[1], roots[1], ...roots.slice(2, 7)]
        : [roots[0], roots[1], roots[1], roots[2]];
      await run(
        t,
        roots,
        pages,
        {
          profile,
          navigation: {
            [roots[1]]: { status: 503 },
            [roots[2]]: { status: 404 },
          },
        },
        expected,
        (visits, ledger) => {
          assert.equal(ledger.pages, deep ? 8 : 3);
          assert.equal(visits.length, ledger.pages);
          assert.equal(ledger.retries[roots[1]], deep ? 2 : 1);
          assert.ok(ledger.recovery.secs || ledger.recovery.nanos);
          assert.equal(
            visits.find((v) => v.original_url === roots[2]).stop,
            "unavailable",
          );
          assert.ok(visits.every((v) => v.depth <= (deep ? 2 : 1)));
        },
      );
    },
  );
}

test("verified redirects, cycles, adequate answers and no gain prune traversal", async (t) => {
  const [alias, answer, mirror, empty, cycle] = [
    "alias",
    "answer",
    "answer-copy",
    "empty",
    "cycle",
  ].map((p) => docs + p);
  await run(
    t,
    [alias, answer, mirror, empty, cycle],
    {
      [alias + "/"]: "«See instructions» " + alias + "#again",
      [answer]: "«Run the installer»",
      [mirror]: "«Should stay closed»",
      [empty]: "Nothing useful here. " + docs + "unrelated",
      [cycle]: "«See instructions» https://x.com/i/status/1",
    },
    { navigation: { [alias]: { redirects: [alias + "/"] } } },
    [alias + "/", answer, empty, cycle],
    (visits, ledger) => {
      assert.equal(ledger.pages, 4);
      assert.equal(visits[0].original_url, alias);
      assert.equal(visits[0].resolved_url, alias + "/");
      assert.deepEqual(
        visits.map((v) => v.stop),
        [
          "duplicate or excluded",
          "adequate evidence",
          "no gain",
          "duplicate or excluded",
        ],
      );
    },
  );
});

test("original command, dated migration, conflicting newer claim and community lead stay separate", async (t) => {
  const [update, conflict, forum] = ["migration", "date", "forum"].map(
    (p) => docs + p,
  );
  await run(
    t,
    [forum, update, conflict],
    {
      [update]: "«In v2 replace orchid old with orchid new»",
      [conflict]: "«2026 default orchid new»",
      [forum]: "«Suggestion from another reader»",
    },
    {},
    [update, conflict, forum],
    (visits, ledger, bundle, note) => {
      assert.deepEqual(
        visits.map((v) => v.evidence[0].decision),
        ["verified_change", "conflict", "community_lead"],
      );
      assert.equal(visits[0].historical, "orchid old");
      assert.equal(visits[0].evidence[0].verified_on, visits[0].retrieved_on);
      assert.equal(visits[1].evidence[0].verified_on, null);
      for (const text of [bundle, note]) {
        assert.match(
          text,
          /Historical \(bookmark\).*orchid old.*\n.*Verified change on \d{4}-\d\d-\d\d/,
        );
        assert.match(text, /Unresolved conflict/);
        assert.match(text, /Unverified community lead/);
        assert.match(
          text,
          /\[Link #1\] <https:\/\/docs.example.org\/migration>/,
        );
      }
      assert.match(note, /Run orchid old/);
      assert.match(note, /replace orchid old with orchid new/);
    },
  );
});

test("lower CLI limit, invented follow and no evidence do not open new pages", async (t) => {
  const [empty, repo, install] = ["empty", "repo", "install"].map(
    (p) => docs + p,
  );
  await run(
    t,
    [empty, repo],
    {
      [empty]: "«See instructions»",
      [repo]: "«See instructions» " + install,
      [install]: "«Must stay closed»",
    },
    { maxLinks: 2 },
    [empty, repo],
    (visits, ledger, bundle) => {
      assert.equal(ledger.pages, 2);
      assert.deepEqual(
        visits.map((v) => v.stop),
        ["no gain", "page limit"],
      );
      assert.doesNotMatch(bundle, /invented|Must stay closed/);
    },
  );
});
