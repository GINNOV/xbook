import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { join, basename } from "node:path";
import { test } from "node:test";
import { buildCli } from "./benchmark.mjs";
import { cli, prefix } from "./root-fixture.mjs";
import {
  frame,
  legacy,
  lesson,
  sentinel,
  sha,
  source,
  vault,
} from "./archive-fixture.mjs";

buildCli();

const read = (file) => readFileSync(file, "utf8");
function snapshot(dir) {
  return readdirSync(dir, { recursive: true })
    .filter((name) => statSync(join(dir, name)).isFile())
    .map((name) => [name, sha(readFileSync(join(dir, name)))]);
}
function fixture(t) {
  const f = vault();
  const { cwd, env } = f;
  const clearRuns = () => {
    const runs = join(cwd, "runs");
    for (const dir of readdirSync(runs)) {
      chmodSync(join(runs, dir), 0o700);
      chmodSync(join(runs, dir, "assets"), 0o700);
      rmSync(join(runs, dir), { recursive: true });
    }
  };
  t.after(() => {
    clearRuns();
    rmSync(cwd, { force: true, recursive: true });
  });
  const fails = (match, ...args) => {
    const r = spawnSync(cli, args, { cwd, env, encoding: "utf8" });
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stderr, match);
    assert.ok(!r.stderr.includes(sentinel));
  };
  return { ...f, clearRuns, fails };
}

test("git-archive-1 preserves original evidence across moves, same titles and revisions", async (t) => {
  const { cwd, root, call, fails, clearRuns } = fixture(t);
  const a = await legacy(cwd);
  const b = await legacy(cwd, 2);
  const other = await legacy(cwd, 3, "b".repeat(32));
  const original = snapshot(join(cwd, "runs"));
  const initial = call(...a.args);
  const historic = call(...b.args, "--history");
  call(...other.args);
  assert.deepEqual(snapshot(join(cwd, "runs")), original);
  assert.equal(read(join(root, "Prototypes/keep.md")), "unchanged");
  for (const [file] of snapshot(root)) {
    const data = readFileSync(join(root, file));
    assert.ok(!data.includes(sentinel) && !data.includes(cwd), file);
  }
  clearRuns();
  const inbox = join(root, "Inbox", lesson + ".md");
  const content = read(inbox);
  for (const [key, expected] of Object.entries(a.spec)) {
    if (["link_id", "assets", "source", "captured_at"].includes(key)) continue;
    assert.ok(content.includes(key + ": " + JSON.stringify(expected)), key);
  }
  assert.ok(
    content.includes('source: "https://www.youtube.com/watch?v=12345678901"'),
  );
  assert.ok(content.includes('type: "youtube"'));
  assert.ok(content.includes("[[#Stage]]"));
  for (const [result, { spec, image }] of [
    [initial, a],
    [historic, b],
  ]) {
    const note = read(join(cwd, "Synthetic vault", result.note));
    const name = source + "_" + spec.revision + "_" + frame;
    const asset = [prefix, "Assets", source, spec.revision, name].join("/");
    const evidence = [
      prefix,
      "Research",
      source,
      spec.run_id,
      source + "_",
    ].join("/");
    assert.ok(note.includes("![[" + asset + "|320]]"));
    assert.ok(note.includes("[[" + evidence + "transcript.md|Transcript]]"));
    assert.deepEqual(readFileSync(join(cwd, "Synthetic vault", asset)), image);
    assert.match(
      read(join(cwd, "Synthetic vault", evidence + "debug.md")),
      /Read bookmark \| ✓/,
    );
    const manifest = JSON.parse(
      read(join(cwd, "Synthetic vault", evidence + "archive.json")),
    );
    assert.equal(manifest.revision.publication, "draft");
    for (const file of result.verified) {
      const key = file.slice(prefix.length + 1);
      const hash =
        manifest.revision.asset_hashes[key] ??
        manifest.revision.generated_hashes[key];
      assert.equal(hash, sha(readFileSync(join(root, key))));
    }
  }
  // Opening one descriptor per directory would exhaust a typical Mac soft limit.
  for (let i = 0; i < 300; i++)
    mkdirSync(join(root, "Knowledge", "topic-" + i));
  const folder = join(root, "Knowledge", "Git");
  mkdirSync(folder);
  const moved = join(folder, "Renamed.md");
  renameSync(inbox, moved);
  writeFileSync(
    moved,
    content.replace('"unread"', '"read"') + "\n## My notes\nPersonal",
  );
  // Neither neighboring vault notes nor Prototypes participate in lookup.
  copyFileSync(moved, join(cwd, "Synthetic vault", "unrelated.md"));
  copyFileSync(moved, join(root, "Prototypes", "duplicate.md"));
  assert.deepEqual(call("resolve", lesson), {
    ...initial,
    note: prefix + "/Knowledge/Git/Renamed.md",
  });
  assert.deepEqual(call("resolve", lesson, b.spec.revision), historic);
  fails(/Missing revision/, "resolve", lesson, other.spec.revision);
  copyFileSync(moved, inbox);
  fails(/Ambiguous lesson ID/, "resolve", lesson);
  fails(/Ambiguous lesson ID/, "resolve", lesson, b.spec.revision);
});

test("rejects missing, duplicate and modified targets without fallback or repair", async (t) => {
  const { cwd, root, call, fails } = fixture(t);
  const a = await legacy(cwd);
  const result = call(...a.args);
  const before = snapshot(root);
  fails(/Existing lesson/, ...a.args);
  assert.deepEqual(snapshot(root), before);
  const find = (suffix) =>
    join(
      cwd,
      "Synthetic vault",
      result.verified.find((f) => f.endsWith(suffix)),
    );
  const manifest = join(
    root,
    "Research",
    source,
    a.spec.run_id,
    source + "_archive.json",
  );
  const saved = read(manifest);
  const tampered = JSON.parse(saved);
  const hashes = tampered.revision.asset_hashes;
  const candidate = Object.keys(hashes).find((key) =>
    key.endsWith("candidate.png"),
  );
  delete hashes[candidate];
  writeFileSync(manifest, JSON.stringify(tampered));
  fails(/Unverified link/, "resolve", lesson);
  writeFileSync(manifest, saved.replace("Assets/", "Research/"));
  fails(/Asset path mismatch/, "resolve", lesson);
  writeFileSync(manifest, saved);
  const asset = find(frame);
  const duplicate = join(root, "Knowledge", basename(asset).toUpperCase());
  copyFileSync(asset, duplicate);
  fails(/ambiguous asset/, "resolve", lesson);
  rmSync(duplicate);
  for (const file of [asset, find("_transcript.md")]) {
    const data = readFileSync(file);
    writeFileSync(file, "changed");
    fails(/Hash mismatch/, "resolve", lesson);
    rmSync(file);
    fails(/Missing/, "resolve", lesson);
    writeFileSync(file, data);
  }
  const inbox = join(root, "Inbox", lesson + ".md");
  writeFileSync(inbox, read(inbox).replace("Assets/", "Other/"));
  fails(/Draft changed/, "resolve", lesson);
});

test("withholds invalid or sensitive input before creating managed files", async (t) => {
  const { cwd, root, fails } = fixture(t);
  const a = await legacy(cwd);
  const before = snapshot(root);
  for (const [change, match] of [
    [{ reading_status: "other" }, /unknown variant/],
    [{ assets: { [frame]: "0".repeat(64) } }, /hash mismatch/],
    [{ assets: {} }, /Missing or unsafe/],
    [{ assets: { "../x.jpg": sha(a.image) } }, /Unsafe asset/],
    [{ author: "Authorization: Bearer " + sentinel }, /Sensitive/],
  ]) {
    writeFileSync(a.descriptor, JSON.stringify({ ...a.spec, ...change }));
    fails(match, ...a.args);
    assert.deepEqual(snapshot(root), before);
  }
  writeFileSync(a.descriptor, JSON.stringify(a.spec));
  symlinkSync(a.dir, join(root, "Research"));
  fails(/Cannot access/, ...a.args);
  rmSync(join(root, "Research"));
  const meta = join(a.dir, source + "_metadata.md");
  chmodSync(meta, 0o600);
  writeFileSync(meta, "Cookie: session=" + sentinel);
  fails(/Sensitive/, ...a.args);
  assert.deepEqual(snapshot(root), before);
});

test("uses the captured image digest and preserves X thread and OCR links", async (t) => {
  const { cwd, call } = fixture(t);
  const { spec, image } = await legacy(cwd);
  for (const [link, url, kind, expected, n] of [
    ["img_deadbeef", null, "ocr", "img_" + sha(image), "c"],
    ["x_123", "https://x.com/author/status/123", "thread", "x_123", "d"],
  ]) {
    const dir = join(cwd, "runs", link);
    mkdirSync(join(dir, "assets"), { recursive: true });
    const asset = link === "x_123" ? "x_media_00.jpg" : "input_image.jpg";
    writeFileSync(join(dir, "assets", asset), image);
    writeFileSync(join(dir, link + "_metadata.md"), "# Metadata");
    writeFileSync(join(dir, link + "_" + kind + ".md"), "Captured evidence");
    writeFileSync(
      join(dir, link + "_note.md"),
      "![[assets/" + asset + "]]\n[[" + link + "_" + kind + "]]",
    );
    const id = n.repeat(32);
    const descriptor = join(cwd, link + ".json");
    writeFileSync(
      descriptor,
      JSON.stringify({
        ...spec,
        source: url,
        link_id: link,
        lesson_id: id,
        revision: id,
        run_id: id,
        assets: { [asset]: sha(image) },
      }),
    );
    const result = call("archive", link, descriptor);
    const body = read(join(cwd, "Synthetic vault", result.note));
    const target = [
      prefix,
      "Research",
      expected,
      id,
      expected + "_" + kind + ".md",
    ].join("/");
    assert.ok(body.includes("[[" + target + "]]"));
    assert.deepEqual(call("resolve", id), result);
  }
});
