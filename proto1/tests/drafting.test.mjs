import { setupRoot, localConfig } from "./root-fixture.mjs";
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  rmSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fixtures } from "./manifest.mjs";
import { binary, buildCli, replayEvidence } from "./benchmark.mjs";
import { modelScript } from "./codex-fixture.mjs";

buildCli();
const git = [
  "term«staging area» fact«Open a Git 2 repository and edit hello.txt.»",
  "command«git add hello.txt» fact«Check git status for hello.txt staged. If absent, save the edit and retry.»",
  "fact«Run git commit -m demo to save locally. GitHub is unchanged. Use git push to share and look for the commit on GitHub.»",
];

function run(t, lines, goal = "", fault = "") {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-draft-"));
  if (!process.env.KEEP_DRAFTS)
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const file = (name) => join(cwd, name);
  setupRoot(cwd);
  writeFileSync(
    file("source.json"),
    JSON.stringify({
      rows: lines.map((text, i) => ({ seconds: i + 1, text })),
    }),
  );
  writeFileSync(file("codex"), modelScript("lesson-model", { FAULT: fault }), {
    mode: 0o700,
  });
  writeFileSync(
    file("ego-browser"),
    '#!/bin/sh\nexec "$NODE" "$TESTS/browser-fixture.mjs"\n',
    { mode: 0o700 },
  );
  const result = spawnSync(
    binary,
    [
      "run",
      "--backend",
      "codex",
      "--profile",
      "deep",
      "--max-links",
      "0",
      "--max-frames",
      "0",
      "--max-comments",
      "0",
      "--analysis-bytes",
      "24576",
      "--lesson-goal",
      goal,
      "https://youtu.be/12345678901",
    ],
    {
      cwd,
      encoding: "utf8",
      timeout: 60000,
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        BENCHMARK: "1",
        NODE: process.execPath,
        TESTS: import.meta.dirname,
      },
    },
  );
  const base = file("runs/yt_12345678901/yt_12345678901_");
  if (process.env.KEEP_DRAFTS)
    t.diagnostic(
      (fault || (lines.includes("") ? "interval" : "baseline")) + " · " + base,
    );
  if (fault && !["repair", "restore"].includes(fault)) {
    assert.notEqual(result.status, 0);
    assert.ok(!existsSync(base + "note.md"));
    assert.ok(existsSync(base + "outline.json"));
    assert.ok(existsSync(base + "transcript.md"));
    assert.equal(
      JSON.parse(readFileSync(base + "coverage.json")).note_model_review,
      "no published note",
    );
    const ledger = JSON.parse(
      JSON.parse(readFileSync(file("runs/yt_12345678901/.jobs.json")))[1],
    ).ledger;
    assert.equal(
      ledger.research.extra_edits,
      {
        exhaust: 2,
        "missing-step": 2,
        uncited: 2,
        downstream: 1,
        "failed-edit": 1,
      }[fault] ?? 0,
    );
    return result.stderr;
  }
  assert.equal(result.status, 0, result.stderr);
  const read = (suffix) => readFileSync(base + suffix, "utf8");
  const draft = JSON.parse(read("draft.json"));
  const outline = JSON.parse(read("outline.json"));
  const bytes = Buffer.from(read("transcript.md"));
  const requests = readFileSync(file("requests"), "utf8")
    .trim()
    .split("\n")
    .map(JSON.parse);
  const writers = requests.filter((p) => p.includes("Draft ONE"));
  const report = JSON.parse(read("claims.json"));
  assert.equal(report.revision_id, draft.revision_id);
  assert.deepEqual(
    report.claims,
    draft.sections
      .flatMap((s) => s.claims)
      .map((c) => ({ ...c, verdict: "supported" })),
  );
  const reviews = readFileSync(file("reviews"), "utf8")
    .trim()
    .split("\n")
    .map(JSON.parse);
  for (const prompt of reviews) {
    assert.ok(Buffer.byteLength(prompt) + 8192 <= 24576);
    assert.doesNotMatch(
      prompt,
      /archive filler|Unverified invented summary|Check the entire note/,
    );
    if (draft.sections.length > 2)
      assert.ok(
        !draft.sections.every((s) => prompt.includes(s.claims[0].statement)),
      );
  }
  assert.equal(writers.length, draft.sections.length + Number(Boolean(fault)));
  for (const prompt of requests) {
    assert.ok(Buffer.byteLength(prompt) + 16384 <= 24576);
    assert.ok(prompt.includes("Goal: " + JSON.stringify(goal)));
    assert.doesNotMatch(prompt, /archive filler|250-500|COLLECTED SOURCE/);
  }
  for (const [i, s] of draft.sections.entries()) {
    const prereqs = i ? [draft.sections[i - 1].section.section_id] : [];
    assert.deepEqual(s.section.prerequisites, prereqs);
    assert.deepEqual(s.met_prerequisites, prereqs);
    assert.deepEqual(
      s.required_claims,
      s.claims.map((c) => c.claim_id),
    );
    for (const c of s.claims) {
      assert.equal(c.verdict, "unchecked");
      assert.equal(c.revision_id, draft.revision_id);
      assert.equal(c.section_id, s.section.section_id);
      assert.ok(s.prose.includes(c.statement));
      for (const ref of c.citations) {
        const owner = outline.segments.find(
          (r) => r.evidence.evidence_id === ref.evidence_id,
        );
        assert.equal(ref.hash, owner.evidence.hash);
        const { start_byte, end_byte } = ref.original_locator.text;
        assert.ok(
          writers[i].includes(bytes.subarray(start_byte, end_byte).toString()),
        );
      }
    }
  }
  t.diagnostic(
    "lesson-1 · request bytes " + requests.map((p) => Buffer.byteLength(p)),
  );
  if (process.env.KEEP_DRAFTS) t.diagnostic(base + "draft.json");
  assert.doesNotMatch(read("note.md"), /Unverified invented summary/);
  return {
    draft,
    writers,
    note: read("note.md"),
    reviews: reviews.map((p) => JSON.parse(p.split("Data: ").at(-1))),
    report,
  };
}

test("Git prerequisites, named file, evidenced recovery and goal-specific sharing", (t) => {
  const { draft, writers, note } = run(t, git, "explain sharing");
  assert.equal(writers.length, 3);
  assert.doesNotMatch(writers[0], /git add|git push/);
  assert.doesNotMatch(writers[1], /git push/);
  assert.match(writers[1], /"terms":\{"staging area":"the changes/);
  assert.ok(writers[2].includes(draft.sections[1].expected_end_state));
  assert.equal(draft.example, "hello.txt");
  assert.equal(draft.setup, "Git 2 in a repository");
  assert.match(
    note,
    /staging area holds.*?edit hello.txt.*?select only your edit.*?git add hello.txt.*?hello.txt staged.*?save the edit and retry.*?teammate cannot see.*?git push/s,
  );
  assert.doesNotMatch(note, /git add \./);
  assert.doesNotMatch(run(t, git).note, /teammate/);
  t.diagnostic(note);
});

test("brief announcement and English walkthrough retain original labels and code", (t) => {
  const short = run(t, ["fact«Preview opens Friday.»"]);
  assert.equal(short.writers.length, 1);
  assert.doesNotMatch(short.note, /step|recovery|troubleshooting/i);
  const ui = run(t, [
    "fact«Premi Salva modifiche e attendi Salvato.» command«print('caffè')»",
  ]);
  assert.match(
    ui.note,
    /Choose the save button.*Premi Salva modifiche e attendi Salvato/,
  );
  assert.ok(ui.note.includes("print('caffè')"));
  t.diagnostic(short.note + "\n" + ui.note);
});

test("multiple compact groups and oversized sections preserve late selections once", (t) => {
  const facts = Array.from(
    { length: 38 },
    (_, i) => "fact«Setting " + i + " " + "café ".repeat(80) + "OK»",
  );
  const { writers, draft } = run(t, [
    ...facts,
    ...Array(25).fill("archive filler ".repeat(80)),
    "fact«2021 port 3000, 2025 alternative 4100»",
  ]);
  assert.ok(writers.length > 3);
  assert.doesNotMatch(writers[0], /4100/);
  assert.match(writers.at(-1), /2021 port 3000, 2025 alternative 4100/);
  assert.equal(draft.sections.flatMap((s) => s.claims).length, 39);
});

for (const [fault, reason] of Object.entries({
  term: /missing from lesson glossary/,
  uncited: /Uncited required/,
  ref: /outside this section/,
  unready: /Unmet prerequisite/,
  drift: /example or setup changed/,
  omit: /dropped or repeated/,
  literal: /Changed literal/,
  unregistered: /Unregistered or missing claim text/,
}))
  test("withhold " + fault, (t) => {
    const input = fault === "literal" ? ["command«git add hello.txt»"] : git;
    assert.match(run(t, input, "", fault), reason);
  });

test("late transcript and page claims point back to original bytes alongside the admitted frame", async () => {
  const fixture = fixtures("last-caption", "last-page").find(
    (f) => f.id === "long-sources",
  );
  fixture.keep = Boolean(process.env.KEEP_DRAFTS);
  fixture.inspect = ({ directory, outline, readArtifact, bundle }) => {
    if (fixture.keep) console.log("late originals · " + directory);
    const draft = JSON.parse(
      readFileSync(join(directory, "yt_12345678901_draft.json"), "utf8"),
    );
    const reviewed = JSON.parse(
      readFileSync(join(directory, "yt_12345678901_claims.json")),
    );
    const claims = reviewed.claims;
    assert.deepEqual(
      claims,
      draft.sections
        .flatMap((s) => s.claims)
        .map((c) => ({ ...c, verdict: "supported" })),
    );
    for (const fact of Object.values(fixture.late))
      assert.ok(
        readArtifact("note").split("## Research evidence")[0].includes(fact),
      );
    assert.doesNotMatch(bundle, /A supporting example/);
    for (const [key, fact] of Object.entries(fixture.late)) {
      const source = key === "linked" ? "linked_resources" : "transcript";
      const file = Buffer.from(readArtifact(source));
      const claim = claims.find((c) => c.statement === fact);
      assert.ok(
        claim.citations.some((ref) => {
          const owner = outline.segments.find(
            (s) => s.evidence.evidence_id === ref.evidence_id,
          );
          if (!owner || owner.evidence.hash !== ref.hash) return false;
          const { start_byte, end_byte } = ref.original_locator.text;
          return (
            file.subarray(start_byte, end_byte).toString() === "«" + fact + "»"
          );
        }),
      );
    }
    const [image] = draft.images;
    assert.equal(image.capture.kind, "frame");
    const dialog = claims.find((c) => c.statement === "Recovery dialog");
    assert.ok(
      dialog.citations.some(
        (c) => c.evidence_id === image.evidence_id && c.hash === image.hash,
      ),
    );
  };
  assert.deepEqual((await replayEvidence(fixture)).regressions, []);
});

test("synthesis-1 · revise only the deficient section, review its dependents and assemble deterministically", (t) => {
  const { writers, reviews, note, report } = run(t, git, "", "repair");
  assert.deepEqual(
    reviews.map((r) => r.objective),
    [
      "Prepare",
      "Use the staging area",
      "Share",
      "Prepare",
      "Use the staging area",
      "Share",
    ],
  );
  assert.match(reviews[1].previous[0], /pending snapshot/);
  assert.match(reviews[4].previous[0], /changes selected/);
  assert.equal(
    writers.filter((w) => w.includes("Correction requested")).length,
    1,
  );
  assert.doesNotMatch(writers.at(-1), /git add|git push/);
  assert.equal(report.section_hashes.length, 3);
  assert.match(note, /\[!summary\]\n> The staging area holds/);
  assert.doesNotMatch(note, /pending snapshot/);
  assert.match(note, /\[\[#Use the staging area\]\]/);
  assert.match(note, /## Glossary[\s\S]*changes selected/);
  assert.equal(note, run(t, git).note);
  t.diagnostic(note);
});

test("synthesis-1 · keep a minor interval beside the relevant step", (t) => {
  const { note, report } = run(t, [git[0], git[1], "", git[2]]);
  assert.equal(report.decision, "reviewed_with_disclosures");
  assert.match(
    note,
    /## Use the staging area[\s\S]*Gap: Missing caption at 00:00:03[\s\S]*## Share/,
  );
});

for (const [mode, reason] of Object.entries({
  downstream: /Changed prerequisite/,
  "failed-edit": /No supported repair/,
  essential: /Missing verified sharing/,
  incomplete: /Incomplete educational assessment/,
  "missing-verdict": /Missing claim verdict/,
  unsupported: /No supported repair/,
  "missing-step": /Uncited required/,
  exhaust: /Revision budget exhausted/,
}))
  test("synthesis-1 · withhold " + mode, (t) =>
    assert.match(run(t, git, "", mode), reason),
  );

test("synthesis-1 · follow the named-file Git lesson offline", (t) => {
  const { note } = run(t, git);
  const cwd = mkdtempSync(join(tmpdir(), "xbook-git-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const local = (...args) =>
    execFileSync("git", args, {
      cwd,
      encoding: "utf8",
      env: { PATH: process.env.PATH, HOME: cwd, GIT_CONFIG_NOSYSTEM: "1" },
    }).trim();
  local("init", "-q");
  writeFileSync(join(cwd, "hello.txt"), "Hello\n");
  writeFileSync(join(cwd, "leave.txt"), "Untouched\n");
  assert.match(
    note,
    /git add hello\.txt[\s\S]*git status[\s\S]*git commit -m demo[\s\S]*GitHub is unchanged[\s\S]*git push/,
  );
  local("add", "hello.txt");
  assert.equal(local("status", "--short"), "A  hello.txt\n?? leave.txt");
  local(
    "-c",
    "user.name=Fixture",
    "-c",
    "user.email=test@example.invalid",
    "commit",
    "-qm",
    "demo",
  );
  assert.equal(local("ls-tree", "--name-only", "HEAD"), "hello.txt");
  assert.equal(local("remote"), "");
});

test("synthesis-1 · restore an omitted final step from the original", (t) => {
  const { writers, note } = run(t, git, "", "restore");
  assert.match(writers.at(-1), /Uncited required selection 4/);
  assert.doesNotMatch(writers.at(-1), /git add/);
  assert.match(note, /## Share[\s\S]*git push/);
});
