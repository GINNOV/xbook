// delivery-1. From proto1/ with Cargo, Node 24+, sharp and Python 3:
// KEEP_DELIVERY=1 node --test tests/delivery.test.mjs
// Open the printed synthetic vault in Obsidian. Check the Inbox image and
// evidence links after both retries. In the edit case compare the separate
// Research proposal with the unchanged personal edit in Inbox.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import {
  appendFileSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { replayEvidence } from "./benchmark.mjs";
import { fixtures } from "./manifest.mjs";
import { cli, prefix } from "./root-fixture.mjs";
import { sha, vault } from "./archive-fixture.mjs";

const runs = [];
before(async () => {
  execFileSync(
    "cargo",
    ["build", "--locked", "--features", "delivery-fixture"],
    {
      cwd: join(import.meta.dirname, ".."),
    },
  );
  for (let i = 0; i < 2; i++) {
    const fixture = fixtures().find((f) => f.id === "architecture");
    fixture.keep = true;
    fixture.inspect = ({ directory }) => runs.push(directory);
    assert.deepEqual((await replayEvidence(fixture)).regressions, []);
  }
});
after(() => {
  for (const path of runs)
    rmSync(dirname(dirname(path)), { recursive: true, force: true });
});

function hashes(dir) {
  return Object.fromEntries(
    readdirSync(dir, { recursive: true })
      .filter((p) => statSync(join(dir, p)).isFile())
      .map((p) => [p, sha(readFileSync(join(dir, p)))]),
  );
}
function preserved(dir, before) {
  const after = hashes(dir);
  for (const [file, hash] of Object.entries(before))
    assert.equal(after[file], hash, file);
}

function fixture(t, keep = false) {
  const { cwd, root, env, call } = vault();
  const book = join(cwd, "Synthetic vault");
  if (keep && process.env.KEEP_DELIVERY) t.diagnostic("Open as vault: " + book);
  else t.after(() => rmSync(cwd, { recursive: true, force: true }));
  runs.forEach((dir, i) =>
    cpSync(dir, join(cwd, "runs", "run" + i), { recursive: true }),
  );
  const first = ["publish", "run0"];
  const publish = () => call(...first);
  const pending = (...args) => {
    const r = spawnSync(cli, args, {
      cwd,
      env,
      encoding: "utf8",
      timeout: 5000,
    });
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stderr, /Delivery pending/);
    return r.stderr;
  };
  async function pause(stage, args, action) {
    const child = spawn(cli, args, {
      cwd,
      env: { ...env, XBOOK_DELIVERY_PAUSE: stage },
      timeout: 10000,
    });
    const closed = once(child, "close");
    const output = [];
    child.stdout.on("data", (data) => output.push(data));
    try {
      const [data] = await Promise.race([once(child.stderr, "data"), closed]);
      assert.equal(String(data).trim(), "paused " + stage);
      if (action) {
        action();
        child.stdin.end("\n");
        assert.equal((await closed)[0], 0);
        return JSON.parse(Buffer.concat(output));
      }
      child.kill("SIGKILL");
      assert.equal((await closed)[1], "SIGKILL");
    } finally {
      child.kill();
    }
  }
  function initial() {
    const a = publish();
    return {
      a,
      note: join(book, a.note),
      update: ["publish", "run1", a.lesson_id],
    };
  }
  return { cwd, root, call, book, first, publish, pause, initial, pending };
}

function checkLinks(book, note) {
  const links = [...readFileSync(note, "utf8").matchAll(/\[\[([^#|\]]+)/g)];
  assert.ok(links.some(([, path]) => path.endsWith("_input_image.png")));
  for (const [, path] of links) {
    assert.ok(path.startsWith(prefix + "/"));
    const data = readFileSync(join(book, path));
    if (path.endsWith(".png"))
      assert.deepEqual(
        data,
        readFileSync(join(runs[0], "assets/input_image.png")),
      );
  }
}

for (const stage of ["assets", "rename", "commit"]) {
  test("delivery-1 restart twice after kill at " + stage, async (t) => {
    const f = fixture(t, stage === "assets");
    const original = hashes(f.cwd);
    await f.pause(stage, f.first);
    preserved(f.cwd, original);
    const inbox = join(f.root, "Inbox");
    const notes = () => readdirSync(inbox).filter((p) => p.endsWith(".md"));
    assert.equal(notes().length, stage === "commit" ? 1 : 0);
    if (stage === "commit") checkLinks(f.book, join(inbox, notes()[0]));
    assert.ok(
      !Object.keys(hashes(f.root)).some((p) => p.endsWith("_archive.json")),
    );
    const partial = hashes(f.cwd);
    const a = f.publish();
    assert.equal(a.status, "committed");
    if (stage === "rename") {
      const { stage: id } = JSON.parse(
        readFileSync(join(f.cwd, "runs/run0/.delivery.json")),
      );
      const temp = "Synthetic vault/" + prefix + "/Inbox/." + id + ".tmp";
      assert.equal(partial[temp], sha(readFileSync(join(f.book, a.note))));
      assert.ok(!existsSync(join(f.cwd, temp)));
      delete partial[temp];
    }
    preserved(f.cwd, partial);
    const finished = hashes(f.cwd);
    const retry = f.publish();
    assert.equal(retry.status, "already_committed");
    assert.equal(retry.note, a.note);
    assert.deepEqual(hashes(f.cwd), finished);
    assert.deepEqual(notes(), [a.lesson_id + ".md"]);
    checkLinks(f.book, join(f.book, a.note));
    assert.equal(f.call("resolve", a.lesson_id).revision, a.revision);
    if (process.env.KEEP_DELIVERY && stage === "assets")
      t.diagnostic(`Retry: XBOOK_CONFIG_DIR='${f.cwd}' '${cli}' publish run0`);
  });
}

test("delivery-1 late edits leave a separate, stable proposal", async (t) => {
  const f = fixture(t, true);
  const { note, update, a } = f.initial();
  let original;
  const result = await f.pause("rename", update, () => {
    appendFileSync(note, "\n## My notes\nprivate late edit");
    original = hashes(f.cwd);
  });
  assert.equal(result.status, "proposal");
  assert.ok(result.note.includes("/Research/"));
  assert.equal(f.call("resolve", a.lesson_id).revision, a.revision);
  assert.ok(
    !readFileSync(join(f.book, result.note), "utf8").includes(
      "private late edit",
    ),
  );
  assert.deepEqual(f.call(...update), result);
  for (const key of Object.keys(original))
    if (key.endsWith(".tmp")) delete original[key];
  preserved(f.cwd, original);
  if (process.env.KEEP_DELIVERY) t.diagnostic("Proposal: " + result.note);
});

test("delivery-1 moved note retains opaque personal bytes through replacement and recovery", async (t) => {
  const f = fixture(t);
  const { a, note, update } = f.initial();
  const moved = join(f.root, "Knowledge", "Moved.md");
  renameSync(note, moved);
  const tail = Buffer.from("\r\n## My questions\r\nkeep this  ");
  appendFileSync(moved, tail);
  const before = hashes(f.cwd);
  delete before["Synthetic vault/" + prefix + "/Knowledge/Moved.md"];
  await f.pause("commit", update);
  const installed = readFileSync(moved);
  assert.deepEqual(installed.subarray(-tail.length), tail);
  checkLinks(f.book, moved);
  const b = f.call(...update);
  assert.notEqual(a.revision, b.revision);
  assert.equal(f.call("resolve", a.lesson_id).revision, b.revision);
  assert.equal(f.publish().status, "already_committed");
  assert.deepEqual(readFileSync(moved), installed);
  preserved(f.cwd, before);
});

for (const conflict of [
  "generated",
  "copy",
  "identity",
  "properties",
  "sync",
]) {
  test("delivery-1 preserves " + conflict + " conflict", async (t) => {
    const f = fixture(t);
    const { note, update } = f.initial();
    if (conflict === "properties")
      writeFileSync(note, "---\nlesson_id: changed by reader\n---\n");
    if (conflict === "sync")
      writeFileSync(
        note.replace(".md", " (conflicted copy).md"),
        "unidentified",
      );
    if (conflict === "generated") appendFileSync(note, "reader edit");
    if (conflict === "copy") copyFileSync(note, note + " (conflicted copy).md");
    const original = hashes(f.cwd);
    const result =
      conflict === "identity"
        ? await f.pause("rename", update, () => {
            copyFileSync(note, note + ".new");
            renameSync(note + ".new", note);
          })
        : f.call(...update);
    assert.equal(result.status, "proposal");
    preserved(f.cwd, original);
  });
}

test("delivery-1 exhausted lock and unavailable root retain prior note and checkpoint", async (t) => {
  const f = fixture(t);
  const { note, update } = f.initial();
  const before = hashes(f.cwd);
  const holder = spawn(
    "python3",
    [
      "-c",
      `import sys,fcntl
with open(sys.argv[1]) as file:
 fcntl.flock(file,fcntl.LOCK_EX)
 print("locked",flush=True)
 input()`,
      note,
    ],
    { timeout: 10000 },
  );
  try {
    assert.equal(
      String((await once(holder.stdout, "data"))[0]).trim(),
      "locked",
    );
    assert.match(f.pending(...update), /delivery lock/);
  } finally {
    holder.stdin.end("\n");
  }
  preserved(f.cwd, before);
  renameSync(f.root, f.root + ".offline");
  f.pending(...update);
  renameSync(f.root + ".offline", f.root);
  preserved(f.cwd, before);
  assert.equal(f.call(...update).status, "committed");
});

test("delivery-1 changed parent cannot redirect the note", async (t) => {
  const f = fixture(t);
  const { update } = f.initial();
  const before = hashes(f.cwd);
  const inbox = join(f.root, "Inbox");
  const outside = join(f.cwd, "outside");
  mkdirSync(outside);
  await f.pause("rename", update);
  renameSync(inbox, inbox + ".saved");
  symlinkSync(outside, inbox);
  f.pending(...update);
  assert.deepEqual(readdirSync(outside), []);
  rmSync(inbox);
  renameSync(inbox + ".saved", inbox);
  preserved(f.cwd, before);
});

test("delivery-1 damaged staged asset stays pending", async (t) => {
  const f = fixture(t);
  await f.pause("assets", f.first);
  const asset = Object.keys(hashes(f.root)).find((p) => p.endsWith(".png"));
  appendFileSync(join(f.root, asset), "changed");
  const before = hashes(f.cwd);
  f.pending(...f.first);
  assert.deepEqual(hashes(f.cwd), before);
  assert.deepEqual(readdirSync(join(f.root, "Inbox")), []);
});

test("delivery-1 withheld review and changed note never enter Inbox", (t) => {
  const f = fixture(t);
  const run = join(f.cwd, "runs", "run0");
  const before = hashes(f.root);
  const check = join(run, ".resume.json");
  const state = JSON.parse(JSON.parse(readFileSync(check))[1]);
  const name = basename(runs[0]) + "_claims.json";
  const report = JSON.parse(readFileSync(join(run, name)));
  report.decision = "withheld";
  const replacement = JSON.stringify(report);
  writeFileSync(join(run, name), replacement);
  state[3][name] = sha(replacement);
  const data = JSON.stringify(state);
  writeFileSync(check, JSON.stringify([sha(data), data]));
  assert.match(f.pending(...f.first), /unsuccessful review/);
  appendFileSync(
    join(f.cwd, "runs", "run1", basename(runs[1]) + "_note.md"),
    "unreviewed",
  );
  assert.match(f.pending("publish", "run1"), /Changed reviewed evidence/);
  assert.deepEqual(hashes(f.root), before);
  assert.ok(!existsSync(join(f.root, "Inbox")));
});
