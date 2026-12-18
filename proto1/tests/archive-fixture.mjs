// git-archive-1: synthetic fb38057 run layout. Run directly for human QA.
// cargo build --locked && node tests/archive-fixture.mjs
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cli, localConfig, prefix, setupRoot } from "./root-fixture.mjs";
import { screen } from "./visual-fixture.mjs";

export const lesson = "a".repeat(32);
export const source = "yt_12345678901";
export const frame = "frame_01_408s.jpg";
export const sentinel = "PRIVATE_SENTINEL_102";
export const sha = (data) => createHash("sha256").update(data).digest("hex");

export function vault() {
  const cwd = realpathSync(mkdtempSync(join(tmpdir(), "xbook-archive-")));
  const root = setupRoot(cwd);
  const env = localConfig(cwd);
  mkdirSync(join(root, "Prototypes"));
  writeFileSync(join(root, "Prototypes", "keep.md"), "unchanged");
  const call = (...args) =>
    JSON.parse(execFileSync(cli, args, { cwd, env, encoding: "utf8" }));
  return { cwd, root, env, call };
}

export async function legacy(cwd, n = 1, id = lesson) {
  const folder = n === 1 ? source : source + "-" + n;
  const dir = join(cwd, "runs", folder);
  mkdirSync(join(dir, "assets"), { recursive: true });
  const image = await screen("Git revision " + n)
    .jpeg()
    .toBuffer();
  const candidate = await screen("Candidate " + n)
    .png()
    .toBuffer();
  const spec = {
    link_id: source,
    source: "https://youtu.be/12345678901?token=" + sentinel,
    captured_at: "2026-01-02T03:04:05Z",
    lesson_id: id,
    revision: String(n).repeat(32),
    run_id: String(n + 4).repeat(32),
    title: "Git: stage one file",
    author: "Example instructor",
    language: "en",
    difficulty: "beginner",
    topics: ["Version control"],
    tools: ["Git"],
    tags: ["git", "demo"],
    reading_status: "unread",
    assets: { [frame]: sha(image), "candidate.png": sha(candidate) },
  };
  const write = (name, data) =>
    writeFileSync(join(dir, name), data, { mode: 0o400 });
  write("assets/" + frame, image);
  write("assets/candidate.png", candidate);
  write(".resume.json", sentinel);
  write("cookies.txt", sentinel);
  write("provider.log", sentinel);
  write("control.json", sentinel);
  const files = {
    note: [
      "---",
      "title: Old title",
      "private: " + sentinel,
      "---",
      "# Git: stage one file",
      "[[#Stage]]",
      "## Stage",
      "git add hello.txt",
      "![[assets/" + frame + "|320]]",
      "**Evidence** · [[" + source + "_transcript|Transcript]]",
    ].join("\n"),
    metadata: "# Git\n- Channel: Example instructor",
    description: "Stage a file.",
    transcript: "# Transcript\n[06:48] git add hello.txt · " + n,
    comments: "Check git status.",
    comment_analysis: "Community tip",
    plan: "Read the documentation",
    linked_resources: "Documentation excerpt",
    visuals: "- **Original File:** `assets/" + frame + "`",
    image_sources: "attached_text " + sentinel,
    candidates: "[[assets/candidate.png]]",
    coverage: "One step",
    quality_review: "Reviewed",
    debug:
      "| 1 | Read bookmark | ✓ " +
      sentinel +
      " |\nCookie: " +
      sentinel +
      "\nProvider log: " +
      sentinel +
      "\nControl message: " +
      sentinel,
  };
  for (const [kind, data] of Object.entries(files))
    write(source + "_" + kind + ".md", data);
  chmodSync(join(dir, "assets"), 0o500);
  chmodSync(dir, 0o500);
  const descriptor = join(cwd, "draft-" + n + ".json");
  writeFileSync(descriptor, JSON.stringify(spec));
  return {
    dir,
    spec,
    image,
    descriptor,
    args: ["archive", folder, descriptor],
  };
}

if (import.meta.main) {
  const { cwd, call } = vault();
  const first = await legacy(cwd);
  const second = await legacy(cwd, 2);
  console.log("git-archive-1", call(...first.args).note);
  console.log("History", call(...second.args, "--history").note);
  console.log("Open as vault:", join(cwd, "Synthetic vault"));
  console.log("Managed prefix:", prefix);
  console.log("In this terminal run:");
  console.log(`XBOOK_CONFIG_DIR='${cwd}' '${cli}' resolve ${lesson}`);
}
