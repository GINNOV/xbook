import { test } from "node:test";
import assert from "node:assert/strict";
import { buildCli, replayEvidence } from "./benchmark.mjs";
import { fixtures, revision } from "./manifest.mjs";

buildCli();

test("constrained outline resolves both late objectives to original bytes", async (t) => {
  const fixture = fixtures().find((f) => f.id === "long-sources");
  const result = await replayEvidence(fixture);
  t.diagnostic(JSON.stringify({ revision, ...result.evidence }));
  assert.deepEqual(result.regressions, []);
  assert.equal(result.evidence.objectives.length, 2);
  assert.deepEqual(result.embedded, ["recovery"]);
});

test("absent captions, hidden section and disabled comments remain separate gaps", async (t) => {
  const fixture = fixtures().find((f) => f.id === "missing-captions");
  const page = "https://docs.example.org/backup";
  fixture.source.description += " " + page;
  fixture.source.pages = {
    [page]: "Backup documentation <details>«Hidden command»</details>",
  };
  fixture.source.maxComments = 0;
  fixture.forbidden.push("Hidden command");
  fixture.calls = 5;
  fixture.tokenLimit = 4400;
  const result = await replayEvidence(fixture);
  t.diagnostic(JSON.stringify({ revision, ...result.evidence }));
  assert.deepEqual(result.regressions, []);
  assert.deepEqual(result.evidence.gaps, [
    "missing_captions",
    "comments_disabled",
    { hidden_section: "Link #1" },
  ]);
});
