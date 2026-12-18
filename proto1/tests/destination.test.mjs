import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildCli } from "./benchmark.mjs";
import { cli, prefix } from "./root-fixture.mjs";
import { screen } from "./visual-fixture.mjs";

buildCli();

function fixture(t) {
  const base = realpathSync(mkdtempSync(join(tmpdir(), "xbook-root-")));
  t.after(() => rmSync(base, { recursive: true, force: true }));
  const local = join(base, "machine");
  const cwd = join(base, "other");
  const mount = join(base, "Dísco 🧭");
  const vault = join(mount, "Synthetic vault");
  const root = join(vault, prefix);
  const configuration = join(root, "Configuration");
  const preferences = join(configuration, "preferences.json");
  const outside = join(base, "outside");
  const sentinel = join(outside, "unrelated");
  const runs = join(local, "runs");
  mkdirSync(root, { recursive: true });
  mkdirSync(local);
  mkdirSync(cwd);
  mkdirSync(outside);
  writeFileSync(join(cwd, "Cargo.toml"), "");
  writeFileSync(sentinel, "SIBLING SENTINEL");
  const call = (args, env = {}, input = "") =>
    spawnSync(cli, args, {
      cwd,
      env: { PATH: cwd, XBOOK_CONFIG_DIR: local, ...env },
      encoding: "utf8",
      timeout: 20000,
      input,
    });
  const ok = (...args) => {
    const result = call(...args);
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
  };
  const fails = (...args) => {
    const result = call(...args);
    assert.equal(result.status, 1, result.stdout);
    assert.equal(readFileSync(sentinel, "utf8"), "SIBLING SENTINEL");
    assert.ok(!existsSync(join(cwd, "runs")));
    return result.stderr;
  };
  const setup = ["setup", "--xbook-root", root, "--vault-prefix", prefix];
  const store = (value) =>
    writeFileSync(join(cwd, "input.json"), JSON.stringify(value));
  const configure = ["configure", "--settings", "input.json"];
  return {
    local,
    cwd,
    mount,
    vault,
    root,
    configuration,
    preferences,
    outside,
    sentinel,
    runs,
    ok,
    fails,
    setup,
    store,
    configure,
  };
}

test("root-1 · setup, precedence and a foreign override from a different directory", (t) => {
  const f = fixture(t);
  const foreign = join(f.outside, "XBook");
  mkdirSync(foreign);
  assert.match(f.fails(["run", "--xbook-root", f.root, "input.png"]), /setup/);
  f.fails(["setup", "--xbook-root", foreign, "--vault-prefix", "../XBook"]);
  f.fails(f.setup, { XBOOK_CONFIG_DIR: join(f.vault, "private") });
  assert.ok(!existsSync(join(f.vault, "private")));
  f.ok(f.setup);
  assert.ok(f.ok(["check-root"]).includes(prefix));
  assert.ok(f.fails(["check-root"], { XBOOK_ROOT: foreign }).includes(foreign));
  const check = ["check-root", "--xbook-root"];
  f.ok([...check, f.root], { XBOOK_ROOT: foreign });
  f.fails([...check, foreign], { XBOOK_ROOT: f.root });
  f.fails([...check, f.root + "/../XBook"]);
  f.fails(["setup", "--xbook-root", foreign, "--vault-prefix", "XBook"]);
  assert.deepEqual(readdirSync(foreign), []);
  assert.deepEqual(readdirSync(f.root), ["Configuration"]);
  assert.deepEqual(readdirSync(f.configuration), ["preferences.json"]);
  assert.deepEqual(readdirSync(f.runs), []);
});

test("root-1 · missing, read-only, unreadable and unhydrated destinations suspend", (t) => {
  const f = fixture(t);
  const absent = f.mount + "-absent";
  renameSync(f.mount, absent);
  f.fails(f.setup);
  assert.ok(!existsSync(f.mount));
  renameSync(absent, f.mount);
  f.ok(f.setup);
  renameSync(f.mount, absent);
  assert.ok(f.fails(["run", "sample.png"]).includes(f.root));
  assert.ok(!existsSync(f.mount));
  renameSync(absent, f.mount);
  for (const [path, mode] of [
    [f.root, 0o555],
    [f.configuration, 0o555],
    [f.preferences, 0o444],
    [f.preferences, 0],
  ]) {
    chmodSync(path, mode);
    try {
      assert.ok(f.fails(["check-root"]).includes(f.root));
    } finally {
      chmodSync(path, path === f.preferences ? 0o600 : 0o700);
    }
  }
  writeFileSync(f.preferences, "");
  assert.match(f.fails(["check-root"]), /Suspended/);
  rmSync(f.preferences);
  f.fails(["check-root"]);
  assert.ok(!existsSync(f.preferences));
  assert.deepEqual(readdirSync(f.runs), []);
});

test("root-1 · replaced parents and linked leaves never redirect configuration", (t) => {
  const f = fixture(t);
  f.store({ profile: "quick" });
  symlinkSync(f.outside, f.configuration);
  f.fails(f.setup);
  rmSync(f.configuration);
  f.ok(f.setup);
  renameSync(f.vault, f.vault + "-old");
  mkdirSync(f.vault);
  renameSync(
    join(f.vault + "-old", "Shared team"),
    join(f.vault, "Shared team"),
  );
  f.fails(["check-root"]);
  renameSync(
    join(f.vault, "Shared team"),
    join(f.vault + "-old", "Shared team"),
  );
  rmSync(f.vault, { recursive: true });
  renameSync(f.vault + "-old", f.vault);
  f.ok(["check-root"]);
  rmSync(f.preferences);
  symlinkSync(f.sentinel, f.preferences);
  f.fails(f.configure);
  renameSync(f.configuration, f.configuration + "-old");
  symlinkSync(f.outside, f.configuration);
  f.fails(f.configure);
  assert.deepEqual(readdirSync(f.outside), ["unrelated"]);
  rmSync(f.configuration);
  mkdirSync(f.configuration);
  writeFileSync(f.preferences, "{}");
  assert.match(f.fails(f.configure), /identity changed/);
  assert.equal(readFileSync(f.preferences, "utf8"), "{}");
});

async function imageFixture(t) {
  const f = fixture(t);
  f.ok(f.setup);
  const image = join(f.outside, "chosen 🖼.png");
  await screen("Image fixture").png().toFile(image);
  const log = join(f.cwd, "requests");
  writeFileSync(
    join(f.cwd, "codex"),
    `#!/bin/sh
exec "${process.execPath}" "${import.meta.dirname}/role-model.mjs" "${log}" codex "$@"\n`,
    { mode: 0o700 },
  );
  const tesseract = join(f.cwd, "tesseract");
  writeFileSync(tesseract, "#!/bin/sh\necho header\n", { mode: 0o700 });
  return { ...f, image, log, tesseract };
}

test("root-1 · stored defaults reach CLI and TUI, only one outside image enters the run", async (t) => {
  const f = await imageFixture(t);
  const pointer = readFileSync(join(f.local, "root.json"), "utf8");
  const defaults = {
    profile: "quick",
    learning: { examples: "WORKED EXAMPLE 101" },
  };
  f.store(defaults);
  f.ok(f.configure);
  assert.match(f.ok(["check-root"]), /profile quick/);
  const saved = readFileSync(f.preferences, "utf8");
  assert.doesNotMatch(saved, /machine|Synthetic vault|SIBLING/);
  assert.doesNotMatch(pointer, /WORKED EXAMPLE|quick/);
  for (const bad of [
    { api_key: "SECRET" },
    { default: { token: "SECRET" } },
    { profile: "bad" },
  ]) {
    f.store(bad);
    f.fails(f.configure);
    assert.equal(readFileSync(f.preferences, "utf8"), saved);
  }
  const link = join(f.cwd, "linked.png");
  symlinkSync(f.image, link);
  f.fails(["run", link]);
  assert.ok(!existsSync(f.log));
  assert.match(
    f.ok(["run", "--profile", "deep", "--max-links", "0", f.image]),
    /Profile Deep/,
  );
  assert.match(f.ok(["tui", f.image], {}, "1\nq\n"), /Quick/);
  const runsBeforeRepeat = readdirSync(f.runs);
  const requestsBeforeRepeat = readFileSync(f.log, "utf8");
  assert.match(
    f.fails(["run", "--max-links", "0", f.image]),
    /Choose --repeat ACTION\. No capture started/,
  );
  assert.deepEqual(readdirSync(f.runs), runsBeforeRepeat);
  assert.equal(readFileSync(f.log, "utf8"), requestsBeforeRepeat);
  assert.match(
    f.ok(["run", "--repeat", "refresh", "--max-links", "0", f.image]),
    /Profile Quick/,
  );
  const requests = readFileSync(f.log, "utf8");
  assert.match(requests, /WORKED EXAMPLE 101/);
  assert.doesNotMatch(requests, /SIBLING SENTINEL|unrelated|chosen 🖼/);
  const first = JSON.parse(requests.split("\n")[0]);
  assert.deepEqual(first.files, ["input_image.png"]);
  assert.equal(readFileSync(f.preferences, "utf8"), saved);
});

test("root-1 · a mount disappearing during OCR preserves the last verified checkpoint", async (t) => {
  const f = await imageFixture(t);
  writeFileSync(
    f.tesseract,
    `#!/bin/sh
/bin/mv "${f.mount}" "${f.mount}-offline"
echo header\n`,
  );
  const error = f.fails(["run", "--max-links", "0", f.image]);
  assert.ok(error.includes(f.root), error);
  const [name] = readdirSync(f.runs);
  assert.ok(existsSync(join(f.runs, name, ".resume.json")));
  assert.ok(!existsSync(join(f.runs, name, name + "_ocr.md")));
  assert.ok(!existsSync(f.mount));
  renameSync(f.mount + "-offline", f.mount);
  writeFileSync(f.tesseract, "#!/bin/sh\necho header\n");
  assert.match(f.ok(["resume", name]), /Obsidian note/);
});
