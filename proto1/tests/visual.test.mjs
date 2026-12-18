import { setupRoot, localConfig } from "./root-fixture.mjs";
import { modelScript } from "./codex-fixture.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  readdirSync,
  rmSync,
} from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import sharp from "sharp";
import { binary, buildCli } from "./benchmark.mjs";

buildCli();
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
function replay(
  t,
  { input, files, responses, profile = "deep", ocr = true, times = [] },
) {
  const cwd = mkdtempSync(join(tmpdir(), "visual-93-"));
  if (process.env.KEEP_VISUALS) t.diagnostic(cwd);
  else t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const write = (name, data) => writeFileSync(join(cwd, name), data);
  setupRoot(cwd);
  write("responses.json", JSON.stringify(responses));
  for (const [name, data] of Object.entries(files)) write(name, data);
  const FRAME_PLAN = JSON.stringify({
    frames: times.map((timestamp_sec) => ({
      timestamp_sec,
      reason: "Terminal",
    })),
  });
  for (const tool of ["ego-browser", "codex", ...(ocr ? ["tesseract"] : [])]) {
    const script = tool === "ego-browser" ? "browser-fixture" : "visual-reader";
    writeFileSync(
      join(cwd, tool),
      tool === "codex"
        ? modelScript("visual-reader", { FRAME_PLAN })
        : `#!/bin/sh\nexec "$NODE" "$TESTS/${script}.mjs" ${tool} "$@"\n`,
      { mode: 0o700 },
    );
  }
  execFileSync(
    binary,
    [
      "run",
      "--backend",
      "codex",
      "--profile",
      profile,
      "--max-links",
      "0",
      "--max-frames",
      String(times.length),
      "--note",
      "Supplied caption",
      input,
    ],
    {
      cwd,
      timeout: 60000,
      stdio: "pipe",
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        NODE: process.execPath,
        TESTS: import.meta.dirname,
        FRAME_PLAN,
      },
    },
  );
  const dir = join(cwd, "runs");
  const [id] = readdirSync(dir);
  const read = (suffix) =>
    readFileSync(join(dir, id, id + "_" + suffix + ".md"), "utf8");
  const calls = readFileSync(join(cwd, "calls"), "utf8").trim().split("\n");
  t.diagnostic(calls.join(", "));
  const writer = readFileSync(join(cwd, "writer"), "utf8");
  assert.doesNotMatch(writer, /--force|wrong\.example/);
  const manifest = JSON.parse(read("image_sources").split("```")[1].slice(4));
  assert.deepEqual(manifest.attached_text, ["Supplied caption"]);
  return {
    calls,
    images: manifest.images,
    read,
    asset: (path) => readFileSync(join(dir, id, path)),
    assets: readdirSync(join(dir, id, "assets")),
  };
}

test("dense terminal retains one changed digit and rejects unusable or repeated captures before either reader", async (t) => {
  const command = (n) => "tool sync --dry-run --jobs " + n;
  const terminal = (n) =>
    sharp(
      Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="960" height="540">
    <rect width="100%" height="100%" fill="#142234"/>
    <g fill="white" font-size="16" font-family="monospace">
    ${Array.from({ length: 22 }, (_, i) => `<text x="20" y="${22 + i * 22}">workspace / staging / queue ${i} ... ready</text>`).join("")}
    <text x="20" y="516">$ ${command(n)}</text></g></svg>`),
    );
  const first = await terminal(7).jpeg({ quality: 90 }).toBuffer();
  const changed = await terminal(8).jpeg({ quality: 90 }).toBuffer();
  const frame = (n) => ({
    keep: true,
    answer: "Terminal",
    cleaned_text: command(n),
  });
  const result = replay(t, {
    input: "https://youtu.be/12345678901",
    times: [10, 20, 30, 40, 50, 60, 70],
    files: {
      "10.jpg": "corrupt",
      "20.jpg": await sharp({
        create: { width: 960, height: 540, channels: 3, background: "black" },
      })
        .jpeg()
        .toBuffer(),
      "30.jpg": await terminal(7).blur(3).jpeg().toBuffer(),
      "40.jpg": first,
      "50.jpg": first,
      "60.jpg": await terminal(7).jpeg({ quality: 85 }).toBuffer(),
      "70.jpg": changed,
    },
    responses: { [hash(first)]: frame(7), [hash(changed)]: frame(8) },
  });
  assert.deepEqual(result.calls, [
    "ocr frame_04_40s.jpg",
    "vision frame_04_40s.jpg",
    "ocr frame_07_70s.jpg",
    "vision frame_07_70s.jpg",
  ]);
  for (const reason of [
    "corrupt",
    "blank",
    "blurred",
    "exact duplicate",
    "near duplicate",
  ])
    assert.ok(result.read("debug").includes(reason), reason);
  assert.deepEqual(
    result.images.map((x) => x.source.verified_text),
    [command(7), command(8)],
  );
  assert.deepEqual(result.asset(result.images[1].original), changed);
  assert.ok(result.read("visuals").includes(command(8)));
});

for (const profile of ["deep", "quick"]) {
  test(
    "architecture " +
      profile +
      " preserves bytes and only publishes valid numbered steps",
    async (t) => {
      const names = ["Gateway", "Queue", "Worker"];
      const bytes = await sharp(
        Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="900" height="300">
      <rect width="100%" height="100%" fill="white"/>
      <path d="M170 150 H730" stroke="black" stroke-width="4"/>
      ${names
        .map(
          (
            name,
            i,
          ) => `<rect x="${55 + i * 300}" y="105" width="190" height="90" fill="#def" stroke="#246"/>
      <text x="${150 + i * 300}" y="158" font-size="28" text-anchor="middle">${name}</text>`,
        )
        .join("")}
    </svg>`),
      )
        .png()
        .toBuffer();
      const boxes = names.map((label, i) => ({
        label,
        step: "Inspect " + label,
        x: (45 + i * 300) / 900,
        y: 0.3,
        w: 210 / 900,
        h: 0.4,
      }));
      const result = replay(t, {
        input: "diagram.png",
        files: { "diagram.png": bytes },
        profile,
        ocr: profile === "deep",
        responses: {
          [hash(bytes)]: {
            visual_description: "Architecture",
            cleaned_text: names.join(" -> "),
            annotations: [
              null,
              { ...boxes[0], x: "left" },
              ...[-0.1, 0.95].map((x) => ({ ...boxes[0], x })),
              { ...boxes[0], w: 0 },
              { ...boxes[0], y: 0, h: 0.2 },
              { ...boxes[0], step: "unrelated" },
              { ...boxes[0], x: boxes[1].x },
              ...boxes,
            ],
          },
        },
      });
      assert.deepEqual(
        result.calls,
        profile === "deep"
          ? ["ocr input_image.png", "vision input_image.png"]
          : ["vision input_image.png"],
      );
      const [image] = result.images;
      assert.equal(image.source.sha256, hash(bytes));
      assert.deepEqual(result.asset(image.original), bytes);
      assert.equal(image.source.verified_text, names.join(" -> "));
      assert.deepEqual([image.source.width, image.source.height], [900, 300]);
      if (profile === "quick") {
        assert.equal(image.source.ocr_status, "unavailable");
        assert.deepEqual(result.assets, ["input_image.png"]);
        assert.deepEqual(image.steps, []);
        assert.equal(image.copy, null);
        assert.doesNotMatch(
          result.read("visuals"),
          /Callouts|annotated|Inspect/,
        );
      } else {
        assert.match(image.source.raw_ocr, /--force/);
        assert.deepEqual(image.source.word_centers.Gateway, [[150, 150]]);
        assert.equal(image.copy_sha256, hash(result.asset(image.copy)));
        const pixels = await sharp(result.asset(image.copy))
          .removeAlpha()
          .raw()
          .toBuffer();
        assert.deepEqual(
          image.steps.map((s) => s.label),
          names,
        );
        for (const [i, box] of boxes.entries()) {
          const offset = (90 * 900 + 45 + i * 300) * 3;
          assert.deepEqual(
            [...pixels.subarray(offset, offset + 3)],
            [251, 191, 36],
          );
          assert.ok(result.read("note").includes(i + 1 + ". " + box.step));
        }
      }
    },
  );
}
