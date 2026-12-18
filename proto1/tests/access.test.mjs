import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { buildCli } from "./benchmark.mjs";
import { modelScript } from "./codex-fixture.mjs";
import { cli, localConfig, setupRoot } from "./root-fixture.mjs";

// From proto1 run KEEP_ACCESS=1 node --test tests/access.test.mjs.
// In each printed directory compare terminal.txt and runs/x_1/x_1_debug.md.
// The actions file records the browser calls, including any handoff or finish.
buildCli();

function replay(t, page) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-access-"));
  const file = (name) => join(cwd, name);
  if (process.env.KEEP_ACCESS === "1") t.diagnostic(cwd);
  else t.after(() => rmSync(cwd, { recursive: true, force: true }));
  setupRoot(cwd);
  writeFileSync(file("source.json"), "{}");
  writeFileSync(file("codex"), modelScript("benchmark-model"), { mode: 0o700 });
  writeFileSync(file("ego-browser"), '#!/bin/sh\nexec "$NODE" "$FIXTURE"\n', {
    mode: 0o700,
  });
  const result = spawnSync(
    cli,
    [
      "run",
      "--backend",
      "codex",
      "https://x.com/alice/status/1?session=SECRET",
    ],
    {
      cwd,
      encoding: "utf8",
      timeout: 15000,
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        NODE: process.execPath,
        FIXTURE: join(import.meta.dirname, "access-fixture.mjs"),
        PAGE: JSON.stringify(page),
      },
    },
  );
  const terminal = result.stdout + result.stderr;
  writeFileSync(file("terminal.txt"), terminal);
  const artifact = (suffix) => file("runs/x_1/x_1_" + suffix + ".md");
  const read = (suffix) => readFileSync(artifact(suffix), "utf8");
  assert.match(terminal, /Running Stage 4/);
  assert.match(read("thread"), /Source instructions/);
  assert.ok(existsSync(file("runs/x_1/.resume.json")));
  const actions = readFileSync(file("actions"), "utf8").trim().split("\n");
  const debug = read("debug");
  for (const text of [terminal, debug])
    assert.doesNotMatch(
      text,
      /SECRET|docs\.example|Install the offline|raw error|Dispatch halted/,
    );
  return { terminal, debug, actions, artifact, read, status: result.status };
}

for (const [name, gate] of [
  ["control", ""],
  ["hidden modal", '<div hidden aria-modal="true">Sign in</div>'],
  [
    "hidden login",
    '<div style="display:none"><form action="/login"><input type=password></form></div>',
  ],
]) {
  test("Stage 4 reads " + name, (t) => {
    const f = replay(t, { gate });
    assert.equal(f.status, 0, f.terminal);
    assert.deepEqual(f.actions, [
      "x",
      "resource",
      "inspect",
      "extract",
      "inspect",
      "finish",
    ]);
    assert.match(f.read("linked_resources"), /«Install the offline package»/);
    assert.match(f.terminal, /Running Stage 5/);
  });
}

for (const [name, page, reason, action, handoff] of [
  [
    "login",
    {
      gate: '<div aria-modal="true"><form action="/login">SECRET<input type=password></form></div>',
    },
    /Sign-in/,
    /complete.*sign-in/i,
    true,
  ],
  [
    "consent",
    { gate: "<dialog open>Accept cookies</dialog>" },
    /consent/i,
    /review.*choice/i,
    true,
  ],
  [
    "challenge",
    { gate: '<iframe src="/captcha"></iframe>' },
    /challenge/i,
    /complete.*challenge/i,
    true,
  ],
  [
    "late consent",
    { late: '<form action="/consent">SECRET</form>', exitFailure: true },
    /consent/i,
    /review.*choice/i,
    true,
  ],
  ["rate limit", { status: 429 }, /rate limited/i, /wait/i, false],
  ["denial", { status: 403 }, /denied/i, /check.*permission/i, false],
  [
    "unknown modal",
    { gate: '<div aria-modal="true">SECRET</div>' },
    /access.*unclear/i,
    /inspect.*page/i,
    true,
  ],
  [
    "unknown error",
    { fault: true },
    /unverified|could not verify/i,
    /check.*Ego Lite/i,
    false,
  ],
  [
    "takeover",
    { takeover: true },
    /ownership lost/i,
    /return.*control/i,
    false,
  ],
]) {
  test("Stage 4 stops on " + name, (t) => {
    const f = replay(t, page);
    assert.equal(f.status, 1);
    assert.deepEqual(f.actions, [
      "x",
      "resource",
      ...(page.status ? [] : ["inspect"]),
      ...(page.late ? ["extract", "inspect"] : []),
      ...(handoff ? ["handoff"] : []),
    ]);
    assert.ok(!existsSync(f.artifact("linked_resources")));
    assert.doesNotMatch(f.terminal, /Running Stage 5/);
    const stop = f.terminal.match(/Stage 4 failed: (Ego Lite: .+)/)?.[1];
    assert.ok(stop, f.terminal);
    assert.ok(f.debug.includes(stop));
    assert.match(f.debug, /Stage 4: Read linked pages — Stage failed/);
    for (const text of [stop, f.debug]) {
      assert.match(text, reason);
      assert.match(text, action);
      assert.match(text, /resume/i);
      if (name !== "login") assert.doesNotMatch(text, /sign-in/i);
    }
  });
}
