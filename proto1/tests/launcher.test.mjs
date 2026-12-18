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
  rmSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const root = join(import.meta.dirname, "..");
execFileSync("cargo", ["build", "--locked", "--quiet"], { cwd: root });
const video = "https://youtu.be/12345678901?title=Git+tutorial";
const id = "yt_12345678901";
const file = (suffix) => `runs/${id}/${id}_${suffix}.md`;

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-launcher-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  setupRoot(cwd);
  for (const tool of ["ego-browser", "codex"])
    writeFileSync(
      join(cwd, tool),
      tool === "codex"
        ? modelScript("launcher-child")
        : `#!/bin/sh\nexec "$NODE" "$STUB" ${tool} "$@"\n`,
      { mode: 0o700 },
    );
  const read = (path) =>
    existsSync(join(cwd, path)) ? readFileSync(join(cwd, path), "utf8") : "";
  function start(args, wait = "") {
    const child = spawn(join(root, "target/debug/proto1"), args, {
      cwd,
      timeout: 12000,
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        NODE: process.execPath,
        STUB: join(import.meta.dirname, "launcher-child.mjs"),
        WAIT: wait,
      },
    });
    let output = "";
    for (const stream of [child.stderr, child.stdout])
      stream.on("data", (chunk) => (output += chunk));
    const done = new Promise((resolve) => child.on("close", resolve));
    return {
      async until(text) {
        const start = performance.now();
        while (!output.includes(text)) {
          assert.ok(
            child.exitCode === null && performance.now() - start < 6000,
            output,
          );
          await sleep(5);
        }
        return output;
      },
      async command(cmd, ack) {
        const start = performance.now();
        child.stdin.write(cmd + "\n");
        const out = await this.until(ack);
        const ms = performance.now() - start;
        console.log(cmd, "feedback", Math.round(ms), "ms");
        assert.ok(ms < 250, out);
        return out;
      },
      async end(input, expected = 0) {
        child.stdin.end(input);
        assert.equal(await done, expected, output);
        return output;
      },
    };
  }
  return { cwd, read, start };
}

test("paste Git tutorial, override, keep lower caps, Enter, read note and log", async (t) => {
  const f = fixture(t);
  const out = await f
    .start([])
    .end(
      video +
        "\nl\n0\nf\n0\nc\n2\np\ncomprehensive\nx\npractice\n\n\n\nd\n\nq\n",
    );
  assert.match(out, /Recommend Deep · source suggests a practical tutorial/);
  assert.match(
    out,
    /Profile Comprehensive · 0 links · 2 comments · 0 frame candidates/,
  );
  assert.match(out, /Viewing:.*_note.md/);
  assert.match(out, /Viewing:.*_debug.md/);
  assert.match(f.read(file("debug")), /Profile:\*\* Comprehensive/);
  assert.match(f.read(file("metadata")), /practice/);
  assert.equal(f.read("trace"), "youtube 2\nfinish\n");
  console.log(
    "Git tutorial → Deep → Comprehensive · 0 links, 2 comments, 0 candidates",
  );
});

test("interactive profile ceilings, sticky caps, stage and backend shortcuts", async (t) => {
  const f = fixture(t);
  const out = await f
    .start(["tui", video])
    .end("g\ntriage\nl\n7\nf\n85\np\ndeep\np\ncomprehensive\nb\n1\nl\n0\nq\n");
  assert.match(
    out,
    /Profile Quick · 3 links · 10 comments · 8 frame candidates · 4 vision images/,
  );
  assert.match(
    out,
    /Profile Deep · 7 links · 30 comments · 40 frame candidates · 20 vision images/,
  );
  assert.match(
    out,
    /Profile Comprehensive · 7 links · 30 comments · 85 frame candidates · 40 vision images/,
  );
  assert.match(
    out,
    /Profile Comprehensive · 0 links · 30 comments · 85 frame candidates/,
  );
  assert.match(f.read(file("debug")), /AI Backend:\*\* .gemini./);
  assert.equal(f.read("trace"), "youtube 30\n");
});

test("direct paths use the selected ledger, preserve flags, zero caps and no links", async (t) => {
  const f = fixture(t);
  for (const [goal, profile] of [
    ["unsure", "Deep"],
    ["triage", "Quick"],
    ["dense demonstration", "Comprehensive"],
  ]) {
    const out = await f
      .start([
        "run",
        "-b",
        "codex",
        ...(goal === "unsure" ? [] : ["--repeat", "refresh"]),
        "--goal",
        goal,
        "--note",
        "context",
        "--max-comments",
        "0",
        "--max-frames",
        "0",
        "--max-links",
        "0",
        "https://www.youtube.com/watch?v=12345678901",
      ])
      .end();
    assert.ok(
      out.includes(
        "Profile " + profile + " · 0 links · 0 comments · 0 frame candidates",
      ),
    );
    if (goal === "unsure") assert.match(out, /limited metadata/);
    const dir = out.match(/Run folder · (.*)/)[1];
    const jobs = JSON.parse(
      JSON.parse(readFileSync(join(dir, ".jobs.json"), "utf8"))[1],
    );
    assert.equal(jobs.ledger.profile, profile);
  }
  assert.equal(f.read("trace"), "youtube 0\nfinish\n".repeat(3));
  assert.match(
    await f.start(["run", "--profile", "oops", video]).end("", 1),
    /Choose quick/,
  );
  assert.match(
    await f
      .start(["run", "--repeat", "refresh", "--extra-url", video, video])
      .end("", 1),
    /additional X posts/,
  );
});

test("45 s wait, delayed child confirmation, checkpoint and repeat identity", async (t) => {
  const f = fixture(t);
  await screen("Create a branch").jpeg().toFile(join(f.cwd, "frame.jpg"));
  const app = f.start(
    ["run", "--control", "--max-links", "0", "--profile", "deep", video],
    "1",
  );
  await app.until("actual 18.25s · player buffering");
  const paused = await app.command("pause", "Pause requested");
  assert.doesNotMatch(paused, /acknowledged/);
  const inspected = await app.command("inspect", "Inspect · latest progress");
  assert.match(inspected, /Chapter Branches · target 00:20/);
  assert.match(
    inspected,
    /planned 2 · attempted 1 · captured 0 · inspected 0 · retained 0 · embedded 0/,
  );
  assert.match(inspected, /Model working · 2 calls/);
  assert.match(await app.until("Paused at checkpoint"), /Pause acknowledged/);
  await app.command("inspect", "paused at checkpoint");
  await app.command("resume", "Resume requested");
  await app.until("Resume confirmed");
  await app.until("player buffering · retries 1");
  await app.command("stop", "Stop requested");
  const out = await app.end("", 1);
  assert.match(out, /Stop requested[\s\S]*Browser cancellation confirmed/);
  assert.match(f.read(file("transcript")), /Create a branch/);
  assert.equal(f.read(file("note")), "");
  const repeat = await f
    .start(["tui", "https://www.youtube.com/watch?v=12345678901"])
    .end("q\n");
  assert.match(repeat, /Recommend Deep · source suggests a practical tutorial/);
  assert.ok(repeat.includes("Previous checkpoint · resume " + id));
  const resumed = await f.start(["resume", id]).end();
  assert.match(
    resumed,
    /planned 2 · attempted 4 · captured 2 · inspected 1 · retained 1 · embedded 1 · filtered 1/,
  );
  assert.equal(f.read("trace"), "youtube 30\nwaiting\nwaiting\nfinish\n");
  console.log(
    "Confirmed restart · evidence preserved · 2 captures, 1 distinct frame, 1 embed",
  );
});
