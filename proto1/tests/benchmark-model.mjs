import { section } from "./draft-model.mjs";
import { analyse } from "./evidence-model.mjs";
// Stand-ins for Codex and Tesseract. Resolve attachments by actual bytes.
// The only prose copied by the writer is delimited material in the prompt.
import { readFileSync, appendFileSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";

const [tool, ...args] = process.argv.slice(2);
const ocr = tool === "tesseract";
const prompt = ocr ? "" : readFileSync(0, "utf8");
const image = ocr
  ? args[0]
  : args.includes("-i") && args[args.indexOf("-i") + 1];
function observation() {
  const hash = createHash("sha256").update(readFileSync(image)).digest("hex");
  const observations = JSON.parse(readFileSync("observations.json", "utf8"));
  if (!Object.hasOwn(observations, hash)) throw Error("Unknown image");
  return observations[hash];
}

function draft(bundle) {
  writeFileSync("bundle", bundle);
  const claims = new Map();
  const context = [];
  for (const part of bundle.split(/(?=^\[\d+\] \w+ )/m)) {
    const index = part.match(/^\[(\d+)\] /);
    if (!index) continue;
    const author = part.match(/^\[(@\w+)\]\(/m)?.[1];
    const lines = [...part.matchAll(/«([^»]+)»/g)].map(([, fact]) =>
      author ? author + " " + fact : fact,
    );
    const path = part.match(/^## Visual #\d+: `([^`]+)`/m)?.[1];
    if (path) lines.push("![[" + path + "]]");
    if (!lines.length) context.push(+index[1]);
    for (const line of lines) {
      if (!claims.has(line)) claims.set(line, []);
      claims.get(line).push(+index[1]);
    }
  }
  const gaps = bundle
    .split("\n")
    .filter((line) =>
      /Transcript unavailable|extraction failed|Truncated at|\[truncated\]/.test(
        line,
      ),
    );
  const prose = [
    "---",
    "title: Fixture",
    "---",
    "# Lesson",
    "> [!summary]",
    "## Findings",
    ...claims.keys(),
    "## Open gaps",
    ...gaps,
  ].join("\n");
  const answer = section(prompt, prose);
  if (claims.size) {
    answer.claims = [...claims];
    answer.claims[0][1].push(...context);
  }
  return answer;
}

function respond() {
  if (prompt.includes("Analyse evidence segments")) {
    const rows = analyse(prompt);
    const { omitAssessment } = JSON.parse(readFileSync("source.json", "utf8"));
    if (prompt.includes("For relevant findings")) {
      const inputs = prompt
        .split("Source data follows.\n")[1]
        .trim()
        .split("\n");
      for (const [i, row] of rows.entries()) {
        const { owned } = JSON.parse(inputs[i]);
        const plain = owned.match(/^\w+ documentation$/im)?.[0];
        if (plain) row.findings.push({ category: "fact", text: plain });
        for (const finding of row.findings) {
          const { text } = finding;
          const link = owned.split(text)[1]?.match(/https?:\/\/[^\s]+/);
          const research = { decision: "supplement", primary: true };
          if (/Read the setup|See instructions/.test(text)) {
            research.decision = "follow";
            research.next = link?.[0] ?? "https://docs.example.org/invented";
          } else if (text.includes("2025 default"))
            research.decision = "conflict";
          else if (text.includes("orchid new")) {
            research.decision = "verified_change";
            research.replacement = "orchid new";
          } else if (text.includes("Suggestion")) research.primary = false;
          finding.research = research;
        }
      }
    }
    return rows.filter(({ id }) => id !== omitAssessment);
  }
  if (ocr)
    return "header\n5\t1\t1\t1\t1\t1\t0\t0\t20\t20\t99\t" + observation();
  if (prompt.includes("inspecting a real bookmarked image")) {
    return {
      visual_description: "Diagram",
      cleaned_text: "«" + observation() + "»",
    };
  }
  if (prompt.includes("disciplined research planner")) {
    const pursue = [
      ...prompt.matchAll(
        /^\d+\. URL: (https:\/\/(?:docs\.example\.org|github\.com)\/\S+)/gm,
      ),
    ].map(([, url]) => ({
      url,
      reason: "Documentation",
      primary: !url.includes("forum"),
      historical: prompt.includes("orchid old") ? "orchid old" : null,
      what_to_extract: "Setup for " + url.split("/").at(-1).split("-")[0] + "?",
    }));
    return { pursue, skip: [], reasoning_summary: "Read linked documentation" };
  }
  // Even the fixed Git control must resolve its supplied caption cues.
  if (prompt.includes("selecting key video frames")) return { frames: [] };
  if (prompt.includes("Inspect this real video frame")) {
    const text = observation();
    if (text === "No answer") return { keep: true };
    if (text === "Repeat") return { keep: true, redundant: true, answer: text };
    return { keep: text !== "Talking head", answer: "«" + text + "»" };
  }
  if (prompt.includes("Check the entire note")) return "VERDICT: PASS";
  if (prompt.includes("Draft ONE"))
    return draft(prompt.slice(prompt.indexOf("Begin with ---")));
  throw Error("Unrecognised request");
}

const response = respond();
const output =
  typeof response === "string" ? response : JSON.stringify(response);
const stage = ocr
  ? "ocr"
  : image && prompt.includes("Inspect this real video frame")
    ? "filtering"
    : "model";
const tokens = (text) => Math.ceil(Buffer.byteLength(text) / 4);
appendFileSync(
  "metrics",
  JSON.stringify({
    review: prompt.includes("Check the entire note"),
    stage,
    ms: performance.now(),
    input: tokens(prompt),
    output: ocr ? 0 : tokens(output),
  }) + "\n",
);
console.log(output);
