import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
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
  if (fault || !process.env.KEEP_DRAFTS)
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const file = (name) => join(cwd, name);
  writeFileSync(file("Cargo.toml"), "");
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
        PATH: cwd,
        BENCHMARK: "1",
        NODE: process.execPath,
        TESTS: import.meta.dirname,
      },
    },
  );
  const base = file("runs/yt_12345678901/yt_12345678901_");
  if (fault) {
    assert.notEqual(result.status, 0);
    assert.ok(!existsSync(base + "note.md"));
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
  assert.equal(writers.length, draft.sections.length);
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
  return { draft, writers, note: read("note.md") };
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
}))
  test("withhold " + fault, (t) => {
    const input = fault === "literal" ? ["command«git add hello.txt»"] : git;
    assert.match(run(t, input, "", fault), reason);
  });

test("late transcript and page claims point back to original bytes alongside the admitted frame", async () => {
  const fixture = fixtures("last-caption", "last-page").find(
    (f) => f.id === "long-sources",
  );
  fixture.inspect = ({ directory, outline, readArtifact, bundle }) => {
    const draft = JSON.parse(
      readFileSync(join(directory, "yt_12345678901_draft.json"), "utf8"),
    );
    const claims = draft.sections.flatMap((s) => s.claims);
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
