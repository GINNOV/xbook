import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cli, setupRoot, localConfig } from "./root-fixture.mjs";
import { modelScript } from "./codex-fixture.mjs";
import { screen } from "./visual-fixture.mjs";

export const folder = "yt_12345678901";
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");

export async function replay() {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-recovery-"));
  const file = (name) => join(cwd, name);
  const path = (name) => file("runs/" + folder + "/" + name);
  const read = (name) => readFileSync(file(name), "utf8");
  const clean = () => rmSync(cwd, { recursive: true, force: true });
  const env = {
    ...localConfig(cwd),
    PATH: cwd,
    NODE: process.execPath,
    CHILD: join(import.meta.dirname, "recovery-child.mjs"),
  };
  function run(mode, args = ["resume", folder], input = "") {
    writeFileSync(file("mode"), mode);
    return spawnSync(cli, args, {
      cwd,
      env,
      input,
      encoding: "utf8",
      ...(input === null ? { stdio: "inherit" } : { timeout: 20000 }),
    });
  }
  function record(name) {
    const [checksum, body] = JSON.parse(readFileSync(path(name)));
    assert.equal(hash(body), checksum);
    return JSON.parse(body);
  }
  function snapshot() {
    const [, run, { stages, budget }, hashes] = record(".resume.json");
    const { ledger, operation, space, models } = record(".jobs.json");
    const trace = read("trace").trim().split("\n");
    for (const [name, digest] of Object.entries(hashes))
      assert.equal(hash(readFileSync(path(name))), digest, name);
    return {
      run,
      stages,
      budget,
      hashes,
      ledger,
      operation,
      space,
      models,
      trace,
    };
  }
  try {
    setupRoot(cwd);
    writeFileSync(file("codex"), modelScript("recovery-child"), {
      mode: 0o700,
    });
    writeFileSync(file("ego-browser"), '#!/bin/sh\nexec "$NODE" "$CHILD"\n', {
      mode: 0o700,
    });
    await screen("Overview").jpeg().toFile(file("thumb.jpg"));
    const result = run("seed", [
      "run",
      "--backend",
      "codex",
      "--max-frames",
      "0",
      "https://youtu.be/12345678901",
    ]);
    assert.equal(result.status, 1, result.stderr);
    const start = snapshot();
    assert.equal(
      Object.keys(start.hashes).length,
      8,
      result.stdout + result.stderr,
    );
    assert.equal(start.stages[3][1], "Pending");
    return { file, path, read, run, start, snapshot, clean };
  } catch (error) {
    clean();
    throw error;
  }
}

if (import.meta.main) {
  const f = await replay();
  try {
    const mode = process.argv[2] ?? "missing";
    if (["missing", "interrupt"].includes(mode)) rmSync(f.file("space"));
    console.dir(f.start, { depth: null });
    console.log("Enter resume " + folder + " at the menu. Use q to exit.");
    if (mode === "changed")
      writeFileSync(f.path(folder + "_metadata.md"), "edited");
    f.run(mode, [], null);
    if (mode !== "changed") console.dir(f.snapshot(), { depth: null });
  } finally {
    f.clean();
  }
}
