import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const [before, after] = process.argv
  .slice(2)
  .map((file) => JSON.parse(readFileSync(file, "utf8")));
assert.equal(before.revision, after.revision, "Fixture revision changed");
assert.equal(before.inputHash, after.inputHash, "Fixture material changed");
assert.deepEqual(before.profile, after.profile, "Profile changed");
assert.deepEqual(
  before.cases.map((c) => c.id),
  after.cases.map((c) => c.id),
  "Case list changed",
);
console.log(before.build, "→", after.build, after.revision, after.profile.name);
const rows = [];
for (const [index, current] of after.cases.entries()) {
  const prior = before.cases[index];
  if (!prior.ms || !current.ms) {
    console.error(current.id, prior.regressions, current.regressions);
    process.exitCode = 1;
    continue;
  }
  const times = ({ stages, ...components }) => ({ ...components, ...stages });
  const previous = times(prior.ms);
  const delta = {};
  for (const [key, value] of Object.entries(times(current.ms)))
    delta[key] = Number((value - previous[key]).toFixed(2));
  rows.push({
    case: current.id,
    calls: current.calls - prior.calls,
    input: current.estimatedTokens.input - prior.estimatedTokens.input,
    output: current.estimatedTokens.output - prior.estimatedTokens.output,
    claims: [prior, current]
      .map((c) => c.coverage.found + "/" + c.coverage.total)
      .join(" → "),
    gaps: [prior, current].map((c) => c.gaps.join(",") || "none").join(" → "),
    ...delta,
  });
  const added = current.failures.filter((f) => !prior.failures.includes(f));
  if (added.length || current.regressions.length) {
    console.error(current.id, "regressions", [
      ...new Set([...added, ...current.regressions]),
    ]);
    process.exitCode = 1;
  }
}
console.table(rows);
