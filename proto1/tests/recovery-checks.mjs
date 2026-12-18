import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { folder, replay } from "./recovery.mjs";

const elapsed = ({ secs, nanos }) => secs * 1e9 + nanos;
const resume = "resume " + folder + "\n";
const hash = (data) => createHash("sha256").update(data).digest("hex");

function dormant(before, after) {
  assert.deepEqual(after.hashes, before.hashes);
  assert.deepEqual(after.stages, before.stages);
  assert.deepEqual(after.budget, before.budget);
  assert.equal(after.run, before.run);
  assert.equal(after.space, true);
  assert.deepEqual(after.models, before.models);
  assert.deepEqual(after.ledger, {
    ...before.ledger,
    active: after.ledger.active,
  });
  assert.ok(elapsed(after.ledger.active) >= elapsed(before.ledger.active));
  assert.ok(after.operation >= before.operation);
  return after.trace.slice(before.trace.length);
}

function completed(f, replacements) {
  const end = f.snapshot();
  const start = f.start;
  assert.equal(end.run, start.run);
  assert.equal(end.space, false);
  assert.deepEqual(end.budget, start.budget);
  assert.deepEqual(end.stages.slice(0, 3), start.stages.slice(0, 3));
  assert.ok(end.stages[5][1].Done);
  for (const [file, digest] of Object.entries(start.hashes)) {
    if (file.endsWith("_outline.json")) {
      const original = readFileSync(f.path(".verified-" + digest));
      assert.equal(hash(original), digest);
      const { segments } = JSON.parse(original);
      const current = JSON.parse(readFileSync(f.path(file)));
      assert.deepEqual(current.segments.slice(0, segments.length), segments);
    } else assert.equal(end.hashes[file], digest);
  }
  assert.deepEqual(end.models.slice(0, 2), start.models);
  assert.deepEqual(end.ledger.attempts.slice(0, 2), start.ledger.attempts);
  assert.ok(elapsed(end.ledger.active) > elapsed(start.ledger.active));
  assert.equal(end.ledger.research.pages, 1);
  assert.deepEqual(Object.values(end.ledger.research.retries), [1]);
  assert.ok(elapsed(end.ledger.research.recovery) > 0);
  assert.deepEqual(
    end.trace.filter((s) => s.startsWith("create ")),
    Array(replacements).fill("create XBook " + start.run),
  );
  assert.deepEqual(
    end.trace.filter((s) => s.startsWith("model ")),
    [
      "model overview",
      "model planner",
      "model linked",
      "model writer",
      "model review",
    ],
  );
  assert.equal(end.ledger.attempts.length, 5);
  assert.deepEqual(
    end.trace.filter((s) => /^(retrieve |finish)/.test(s)),
    ["retrieve https://docs.example.org/guide", "finish"],
  );
  assert.equal(
    end.trace.filter((s) => /^capture (youtube|image)/.test(s)).length,
    2,
  );
  assert.equal(
    end.operation,
    end.trace.filter((s) => /^(capture |inventory|model |finish)/.test(s))
      .length,
  );
  const retry = f.run("missing", undefined, "replace\n");
  assert.match(retry.stderr, /Already complete/);
  assert.deepEqual(f.snapshot(), end);
}

export async function checkRecovery(t) {
  await t.test(
    "refusal, explicit replacement and replay from the CLI menu",
    async (t) => {
      const f = await replay();
      t.after(f.clean);
      rmSync(f.file("space"));
      const refused = f.run("missing", [], resume + "\n\nq\n");
      assert.match(
        refused.stdout,
        /Resume Stage 4.*Type replace.*Recovery declined/s,
      );
      const before = f.snapshot();
      assert.deepEqual(dormant(f.start, before), ["inventory"]);
      assert.match(f.run("missing").stderr, /Recovery declined/);
      assert.deepEqual(dormant(before, f.snapshot()), ["inventory"]);
      const accepted = f.run("missing", [], resume + "replace\nq\n");
      assert.match(accepted.stdout, /Running Stage 4/);
      assert.doesNotMatch(accepted.stdout, /Running Stage [123]/);
      completed(f, 1);
    },
  );
  for (const mode of ["interrupt", "owned"]) {
    await t.test(mode + " reuses the verified binding", async (t) => {
      const f = await replay();
      t.after(f.clean);
      if (mode === "interrupt") {
        rmSync(f.file("space"));
        const lost = f.run(mode, undefined, "replace\n");
        assert.match(lost.stderr, /interrupted/);
        assert.deepEqual(dormant(f.start, f.snapshot()), [
          "inventory",
          "inventory",
          "create XBook " + f.start.run,
        ]);
      }
      const result = f.run("owned");
      assert.equal(result.status, 0, result.stderr);
      assert.doesNotMatch(result.stdout, /Type replace/);
      completed(f, mode === "interrupt" ? 1 : 0);
    });
  }
  await t.test(
    "unsafe ownership and lookup failures are never absence",
    async (t) => {
      const f = await replay();
      t.after(f.clean);
      for (const mode of [
        "reader",
        "takeover",
        "unknown",
        "malformed",
        "ambiguous",
        "offline",
        "lookup",
        "access",
      ]) {
        const before = f.snapshot();
        const result = f.run(mode, undefined, "replace\n");
        assert.equal(result.status, 1);
        assert.match(
          result.stderr,
          mode === "access" ? /sign-in or consent/ : /ownership/,
        );
        assert.doesNotMatch(result.stdout, /Type replace|Running Stage/);
        const trace = dormant(before, f.snapshot());
        assert.ok(
          trace.every((s) => s === "inventory" || s.startsWith("use ")),
        );
      }
      writeFileSync(f.file("original-space"), f.read("space"));
      rmSync(f.file("space"));
      const before = f.snapshot();
      const race = f.run("race", undefined, "replace\n");
      assert.match(race.stderr, /ownership lost/);
      assert.deepEqual(dormant(before, f.snapshot()), [
        "inventory",
        "inventory",
      ]);
    },
  );
  await t.test("bad checkpoints stop before browser lookup", async (t) => {
    const f = await replay();
    t.after(f.clean);
    for (const [file, change, reason] of [
      [".resume.json", (data) => data[0]++, /schema/],
      [
        ".resume.json",
        (data) => (data[2].input = "https://youtu.be/12345678902"),
        /Source changed/,
      ],
      [".resume.json", (data) => data[2].stages.pop(), /stages/],
      [".jobs.json", (data) => (data.run = "0".repeat(32)), /run changed/],
      [".jobs.json", (data) => (data.space = false), /binding/],
      [".jobs.json", (data) => data.ledger.attempts.pop(), /charges/],
      [".jobs.json", (data) => (data.operation = 2), /predates/],
      [
        ".jobs.json",
        (data) => (data.ledger.profile = "Quick"),
        /profile changed/,
      ],
      [
        ".jobs.json",
        (data) => (data.ledger.research.recovery.secs = 999),
        /usage/,
      ],
    ]) {
      const saved = readFileSync(f.path(file));
      const data = JSON.parse(JSON.parse(saved)[1]);
      change(data);
      const body = JSON.stringify(data);
      const modified = JSON.stringify([hash(body), body]);
      writeFileSync(f.path(file), modified);
      assert.match(f.run("missing", undefined, "replace\n").stderr, reason);
      assert.equal(readFileSync(f.path(file), "utf8"), modified);
      writeFileSync(f.path(file), saved);
      assert.deepEqual(f.snapshot(), f.start);
    }
    writeFileSync(f.path(folder + "_metadata.md"), "edited");
    assert.match(
      f.run("missing", undefined, "replace\n").stderr,
      /Evidence changed/,
    );
    assert.equal(
      readFileSync(f.path(folder + "_metadata.md"), "utf8"),
      "edited",
    );
    assert.deepEqual(f.read("trace").trim().split("\n"), f.start.trace);
  });
}
