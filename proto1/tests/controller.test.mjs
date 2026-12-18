import { checkRecovery } from "./recovery-checks.mjs";
import { setupRoot, localConfig } from "./root-fixture.mjs";
import { modelScript } from "./codex-fixture.mjs";
import { screen } from "./visual-fixture.mjs";
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  existsSync,
  readdirSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const root = join(import.meta.dirname, "..");
execFileSync("cargo", ["build", "--locked", "--quiet"], { cwd: root });
const video = "https://www.youtube.com/watch?v=12345678901";
const id = "yt_12345678901";
const run = ["run", "--control", "--backend", "codex", video];

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-controller-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const file = (name) => join(cwd, name);
  const read = (name) =>
    existsSync(file(name)) ? readFileSync(file(name), "utf8") : "";
  const set = (mode) => writeFileSync(file("mode"), mode);
  setupRoot(cwd);
  for (const tool of ["ego-browser", "codex", "tesseract"]) {
    writeFileSync(
      file(tool),
      tool === "codex"
        ? modelScript("controller-child")
        : `#!/bin/sh\nexec "$NODE" "$FIXTURE" ${tool} "$@"\n`,
      { mode: 0o700 },
    );
  }
  function start(mode, args = run) {
    set(mode);
    const child = spawn(join(root, "target/debug/proto1"), args, {
      cwd,
      timeout: 15000,
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        NODE: process.execPath,
        FIXTURE: join(import.meta.dirname, "controller-child.mjs"),
      },
    });
    let output = "";
    for (const pipe of [child.stderr, child.stdout])
      pipe.on("data", (chunk) => (output += chunk));
    const done = new Promise((resolve) =>
      child.on("close", (code) => resolve(code)),
    );
    return {
      send: (cmd) => child.stdin.write(cmd + "\n"),
      async wait(text) {
        const start = performance.now();
        while (!(output + read("trace")).includes(text)) {
          assert.ok(
            child.exitCode === null && performance.now() - start < 8000,
            output + read("trace"),
          );
          await sleep(10);
        }
      },
      async end(code) {
        assert.equal(await done, code, output + read("trace"));
        return output;
      },
    };
  }
  return { start, file, read, set, trace: () => read("trace") };
}

test("45-second frame wait acknowledges pause, freezes dispatch and resumes in the same space", async (t) => {
  const f = fixture(t);
  const proc = f.start("pause");
  await proc.wait("wait\n");
  const start = performance.now();
  proc.send("pause");
  await proc.wait("Pause acknowledged");
  const ms = performance.now() - start;
  assert.ok(ms < 1000, String(ms));
  await proc.wait("Paused at checkpoint");
  const trace = f.trace();
  await sleep(350);
  assert.equal(f.trace(), trace);
  assert.doesNotMatch(trace, /finish/);
  console.log(
    `Pause acknowledged in ${Math.round(ms)} ms. Dispatch stayed idle.`,
  );
  f.set("ready");
  proc.send("resume");
  assert.match(await proc.end(0), /Browser cancellation confirmed/);
  const name = trace.split("\n")[0].slice("youtube ".length);
  assert.ok(f.trace().endsWith("finish " + name + "\n"));
  assert.equal(f.trace().match(/youtube/g).length, 1);
});

test("stop during an ad confirms cancellation and restart retains the wait charge", async (t) => {
  const f = fixture(t);
  const proc = f.start("pause");
  await proc.wait("wait\n");
  proc.send("stop");
  assert.match(await proc.end(1), /Browser cancellation confirmed/);
  assert.doesNotMatch(f.trace(), /finish/);
  const recovery = () => {
    const [, data] = JSON.parse(f.read("runs/" + id + "/.jobs.json"));
    return JSON.parse(data).ledger.research.recovery;
  };
  const charged = recovery();
  assert.ok(charged.secs > 0 || charged.nanos > 0);
  assert.ok(charged.secs < 45);
  await f.start("ready", ["resume", id]).end(0);
  assert.deepEqual(recovery(), charged);
  const base = `runs/${id}/${id}_`;
  const coverage = JSON.parse(f.read(base + "coverage.json"));
  const [question] = coverage.topics.flatMap((t) => t.questions);
  assert.match(question.open_gap, /interrupted/);
  assert.equal(question.attempts.length, 1);
  assert.equal(question.attempts[0].seeks, coverage.frames.attempted);
  assert.equal(coverage.frames.inspected, 0);
  assert.match(f.read(base + "visuals.md"), /fixture.*unanswered/);
  assert.match(f.read(base + "coverage.md"), /fixture[\s\S]*OPEN/);
  assert.equal(f.trace().match(/frame/g).length, 1);
});

test("stuck stop remains unconfirmed, takeover blocks resume, verified restart retains usage", async (t) => {
  const f = fixture(t);
  const proc = f.start("stuck");
  await proc.wait("stalled browser");
  const resume = ["resume", id];
  assert.match(await f.start("stuck", resume).end(1), /already active/);
  proc.send("stop");
  const out = await proc.end(1);
  assert.match(out, /Stop requested[\s\S]*Browser stop unconfirmed/);
  assert.doesNotMatch(out, /cancellation confirmed/);
  for (const mode of ["takeover", "reader"]) {
    assert.match(await f.start(mode, resume).end(1), /ownership/);
    assert.doesNotMatch(f.trace(), /finish/);
    assert.equal(f.trace().match(/model/g).length, 2);
  }
  console.log(
    "Stop unconfirmed. Takeover and reader page blocked resume and cleanup.",
  );
  const output = await f.start("ready", resume).end(0);
  assert.match(output, /Verified checkpoint. Charged model calls = 2/);
  assert.doesNotMatch(output, /Running Stage [1-4]/);
  assert.equal(f.trace().match(/youtube/g).length, 1);
  assert.equal(f.trace().match(/finish/g).length, 1);
  console.log("Resumed at stage 5 with two charged calls. Finished once.");
});

for (const mode of ["late", "duplicate", "consent"]) {
  test(mode + " cannot release media or trigger retry or finish", async (t) => {
    const f = fixture(t);
    const proc = f.start(mode);
    if (mode === "late") {
      await proc.wait("frame XBook");
      proc.send("stop");
    }
    await proc.end(1);
    assert.equal(f.trace().match(/frame/g).length, 1);
    assert.doesNotMatch(f.trace(), /finish/);
    assert.deepEqual(readdirSync(f.file("runs/" + id + "/assets")), []);
    const path = f.file(`runs/${id}/${id}_metadata.md`);
    writeFileSync(path, "human edit");
    assert.match(
      await f.start("ready", ["resume", id]).end(1),
      /Evidence changed/,
    );
    assert.equal(readFileSync(path, "utf8"), "human edit");
  });
}

for (const tool of ["codex", "tesseract"]) {
  test(
    "stalled " + tool + " stops without publishing partial work",
    async (t) => {
      const f = fixture(t);
      await screen("Synthetic").png().toFile(f.file("input.png"));
      const proc = f.start(tool, [...run.slice(0, -1), "input.png"]);
      await proc.wait("stalled " + tool);
      proc.send("stop");
      assert.match(await proc.end(1), /Owned child stopped/);
      const dir = readdirSync(f.file("runs"))[0];
      assert.ok(!existsSync(f.file(`runs/${dir}/${dir}_ocr.md`)));
      assert.doesNotMatch(f.trace(), /model/);
    },
  );
}

test("noisy children drain both pipes", async (t) => {
  const f = fixture(t);
  await f
    .start("noise", [...run.slice(0, -1), "--max-frames", "0", video])
    .end(0);
});

for (const mode of ["reader", "takeover"]) {
  test(mode + " at final ownership check prevents cleanup", async (t) => {
    const f = fixture(t);
    const args = [...run.slice(0, -1), "--max-frames", "0", video];
    assert.match(await f.start(mode, args).end(1), /ownership/);
    assert.doesNotMatch(f.trace(), /finish/);
    assert.ok(!existsSync(f.file(`runs/${id}/${id}_note.md`)));
    await f.start("ready", ["resume", id]).end(0);
    const jobs = JSON.parse(
      JSON.parse(readFileSync(f.file(`runs/${id}/.jobs.json`), "utf8"))[1],
    );
    const reviews = jobs.ledger.attempts.filter((a) => a.work === "Review");
    assert.deepEqual(
      reviews.map((a) => a.succeeded),
      [false, true],
    );
  });
}

test("stop during final ownership check cancels pending finish", async (t) => {
  const f = fixture(t);
  const proc = f.start("checking", [
    ...run.slice(0, -1),
    "--max-frames",
    "0",
    video,
  ]);
  await proc.wait("checking ownership");
  proc.send("stop");
  assert.match(await proc.end(1), /Browser stop unconfirmed/);
  assert.doesNotMatch(f.trace(), /finish/);
});

test("restart at Stage 4 with eight verified artifacts", checkRecovery);
