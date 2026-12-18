import { setupRoot, localConfig } from "./root-fixture.mjs";
import { modelScript } from "./codex-fixture.mjs";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdtempSync,
  writeFileSync,
  readFileSync,
  readdirSync,
  existsSync,
  rmSync,
} from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { createInterface } from "node:readline";
import sharp from "sharp";
import { fixtures, profile, replayTargets, revision } from "./manifest.mjs";
import { score } from "./oracle.mjs";

const root = join(import.meta.dirname, "..");
export const binary = join(root, "target/debug/proto1");

export function buildCli() {
  execFileSync(process.env.CARGO || "cargo", ["build", "--locked", "--quiet"], {
    cwd: root,
  });
}
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
const video = "https://www.youtube.com/watch?v=12345678901";
const post = "https://x.com/alice/status/1";

async function materialize(cwd, fixture) {
  const { source, images } = fixture;
  const labels = {},
    observations = {};
  async function create(file, id, label) {
    const detail =
      id === "terminal"
        ? '<text x="10" y="40" font-size="18">workspace / staging / terminal</text><text x="10" y="142" font-size="18">7 jobs queued     dry run     0 writes</text>'
        : "";
    const svg = `<svg width="800" height="180" xmlns="http://www.w3.org/2000/svg"><rect width="100%" height="100%" fill="white"/>${detail}<text x="10" y="95" font-size="26">${label}</text></svg>`;
    const image = sharp(Buffer.from(svg));
    const bytes = await (
      file.endsWith(".png") ? image.png() : image.jpeg()
    ).toBuffer();
    writeFileSync(join(cwd, file), bytes);
    labels[hash(bytes)] = id;
    observations[hash(bytes)] = label;
  }
  if (source.image)
    await create("diagram.png", source.image, images[source.image]);
  if (source.media) await create("sample.png", "sample", "Linked screenshot");
  if (source.ads) await create("ad.jpg", "ad", images.ad);
  if (source.replay) {
    for (const [i, seconds] of replayTargets.entries()) {
      await create(seconds + ".jpg", "git-" + (i + 1), "Git step " + (i + 1));
    }
  }
  for (const [i, row] of source.rows?.entries() ?? []) {
    row.seconds ??= Math.floor(((i + 1) * 4110) / (source.rows.length + 1));
    if (row.image)
      await create(row.seconds + ".jpg", row.image, images[row.image]);
  }
  writeFileSync(join(cwd, "source.json"), JSON.stringify(source));
  writeFileSync(join(cwd, "observations.json"), JSON.stringify(observations));
  return labels;
}

async function capture(cwd, source, input, ...options) {
  const child = spawn(
    binary,
    [
      "run",
      ...options,
      "--backend",
      "codex",
      "--analysis-bytes",
      String(source.analysisBytes ?? profile.analysisBytes),
      "--max-frames",
      String(source.maxFrames ?? profile.maxFrames),
      "--profile",
      source.profile ?? "auto",
      "--max-links",
      String(source.maxLinks ?? profile.maxLinks),
      "--max-comments",
      String(source.maxComments ?? profile.maxComments),
      input,
    ],
    {
      cwd,
      timeout: 60000,
      env: {
        ...localConfig(cwd),
        PATH: cwd,
        BENCHMARK: "1",
        NODE: process.execPath,
        TESTS: import.meta.dirname,
        REPLAY: source.replay ? JSON.stringify(replayTargets) : "",
      },
    },
  );
  const start = performance.now();
  const stages = {};
  let error = "",
    since;
  child.stderr.on("data", (data) => (error += data));
  const lines = createInterface({ input: child.stdout });
  lines.on("line", (line) => {
    if (line.includes("Running Stage")) since = performance.now();
    const stage = line.match(/-> Stage (\d+) (.+?):/);
    if (stage) stages[stage[2]] = performance.now() - since;
  });
  await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code) =>
      code === 0 ? resolve() : reject(Error(error || "CLI failed")),
    );
  });
  if (
    Object.keys(stages).length !== 6 ||
    !Object.values(stages).every(Number.isFinite)
  )
    throw Error("Incomplete stage trace");
  return { stages, elapsed: performance.now() - start };
}

async function measure(fixture, cwd, omitLinked) {
  const { source } = fixture;
  const labels = await materialize(cwd, fixture);
  const input = source.image ? "diagram.png" : source.posts ? post : video;
  setupRoot(cwd);
  for (const tool of ["ego-browser", "codex", "tesseract"]) {
    const script =
      tool === "ego-browser" ? "browser-fixture" : "benchmark-model";
    writeFileSync(
      join(cwd, tool),
      tool === "codex"
        ? modelScript("benchmark-model")
        : `#!/bin/sh\nexec "$NODE" "$TESTS/${script}.mjs" ${tool} "$@"\n`,
      { mode: 0o700 },
    );
  }
  const time = await capture(cwd, source, input);
  const read = (file) => readFileSync(join(cwd, file), "utf8");
  const rounds = existsSync(join(cwd, "rounds"))
    ? read("rounds").trim().split("\n")
    : [];
  const metrics = read("metrics")
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
  const ms = {
    browserStartup: 0,
    adWait: 0,
    seek: 0,
    filtering: 0,
    ocr: 0,
    model: 0,
  };
  let calls = 0,
    inputTokens = 0,
    outputTokens = 0;
  for (const event of metrics) {
    ms[event.stage] += event.ms;
    if (["model", "filtering"].includes(event.stage)) {
      calls++;
      inputTokens += event.input;
      outputTokens += event.output;
    }
  }
  const id = readdirSync(join(cwd, "runs"))[0];
  const dir = join("runs", id);
  const noteFile = join(dir, id + "_note.md");
  if (
    fixture.late &&
    read(join(dir, id + "_transcript.md")).indexOf(fixture.late.transcript) <=
      100000
  )
    throw Error("Late transcript fact was lost or moved inside the preview");
  const outline = JSON.parse(read(join(dir, id + "_outline.json")));
  const { sections, segments, gaps } = outline;
  if (
    !fixture.expectPartial &&
    (segments.some((s) => !s.analysed) || gaps.some((gap) => gap.analysis))
  )
    throw Error("Incomplete segment analysis");
  const objectives = [];
  for (const [key, fact] of Object.entries(fixture.late ?? {})) {
    const source = key === "linked" ? "linked_resources" : key;
    const matches = sections
      .filter((s) => s.source === source)
      .flatMap((s) => s.findings)
      .filter((f) => f.category === "objective" && f.text.includes(fact));
    if (matches.length !== 1)
      throw Error("Missing or repeated objective " + fact);
    const { text, originals } = matches[0];
    const [
      {
        evidence_id,
        bytes: { start, end },
      },
    ] = originals;
    const owner = segments.find(
      (s) => s.evidence.evidence_id === evidence_id,
    )?.evidence;
    const bytes = readFileSync(join(cwd, dir, id + "_" + source + ".md"));
    if (
      !owner ||
      originals.length !== 1 ||
      start < (key === "linked" ? 24000 : 100000) ||
      owner.capture.locator.text.start_byte > start ||
      owner.capture.locator.text.end_byte < end ||
      bytes.subarray(start, end).toString() !== text
    )
      throw Error("Invalid original range for " + fact);
    objectives.push({ source, start, end, text });
  }
  const bundle = read("bundle");
  fixture.inspect?.({
    rounds,
    coverage: JSON.parse(read(join(dir, id + "_coverage.json"))),
    directory: join(cwd, dir),
    metrics,
    jobs: JSON.parse(JSON.parse(read(join(dir, ".jobs.json")))[1]),
    outline,
    bundle,
    readArtifact: (suffix) => read(join(dir, id + "_" + suffix + ".md")),
  });
  let note = read(noteFile);
  if (omitLinked && fixture.late)
    note = note.replace(fixture.late.linked + "\n", "");
  const assets = [],
    embedded = [];
  for (const file of readdirSync(join(cwd, dir, "assets"))) {
    const path = "assets/" + file;
    const label = labels[hash(readFileSync(join(cwd, dir, path)))] ?? "unknown";
    assets.push(label);
    if (note.includes("![[" + path + "]]")) embedded.push(label);
  }
  let editsIntact = true;
  if (fixture.checkEdits) {
    const edited = note + "\nPersonal annotation\n";
    writeFileSync(join(cwd, noteFile), edited);
    await capture(cwd, source, input, "--repeat", "refresh");
    editsIntact =
      read(noteFile) === edited &&
      existsSync(join(cwd, "runs", id + "-2", id + "_note.md"));
  }
  const allowed = [input, ...Object.keys(source.pages ?? {})];
  if (source.media) allowed.push("https://images.example.org/sample.png");
  if (source.replay)
    allowed.push(
      ...["guide", "branches", "remotes"].map(
        (p) => "https://docs.example.org/" + p,
      ),
    );
  const outcome = score(fixture, {
    note,
    bundle,
    reviewed: metrics.some((event) => event.review),
    assets,
    embedded,
    editsIntact,
    calls,
    tokens: inputTokens + outputTokens,
    allowed,
    visited: rounds.filter((line) => /^https?:/.test(line)),
    events: rounds,
  });
  return {
    id: fixture.id,
    ...outcome,
    evidence: { segments: segments.length, gaps, objectives },
    ms: { ...time, ...ms },
    calls,
    estimatedTokens: { input: inputTokens, output: outputTokens },
    events: rounds.filter((line) => /^(ad|seek|timeout|captured)/.test(line)),
    embedded,
  };
}

export async function replayEvidence(fixture, omitLinked = false) {
  const cwd = mkdtempSync(join(tmpdir(), "xbook-bench-"));
  try {
    return await measure(fixture, cwd, omitLinked);
  } finally {
    if (!fixture.keep) rmSync(cwd, { recursive: true, force: true });
  }
}

export async function benchmark({ omitLinked = false, keys = [] } = {}) {
  const git = (...args) =>
    execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
  const build =
    git("rev-parse", "HEAD") +
    (git("status", "--porcelain", "--", ".") ? "-dirty" : "");
  const inputs = fixtures(...keys);
  const inputHash = hash(JSON.stringify(inputs));
  const cases = [];
  for (const fixture of inputs) {
    try {
      cases.push(await replayEvidence(fixture, omitLinked));
    } catch (error) {
      cases.push({ id: fixture.id, regressions: [error.message] });
    }
  }
  return { build, revision, inputHash, profile, cases };
}

if (import.meta.main) {
  buildCli();
  const report = await benchmark({
    omitLinked: process.argv.includes("--omit-linked"),
  });
  console.log(JSON.stringify(report, null, 2));
  if (report.cases.some((c) => c.regressions.length)) process.exitCode = 1;
}
