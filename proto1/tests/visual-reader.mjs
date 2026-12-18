import { section, review } from "./draft-model.mjs";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { basename } from "node:path";
import { createHash } from "node:crypto";

const [tool, ...args] = process.argv.slice(2);
const ocr = tool === "tesseract";
const path = ocr
  ? args[0]
  : args.includes("-i") && args[args.indexOf("-i") + 1];
const prompt = readFileSync(0, "utf8");
if (path) {
  appendFileSync("calls", (ocr ? "ocr " : "vision ") + basename(path) + "\n");
}
if (ocr) {
  console.log(
    "header\n5\t1\t1\t1\t1\t1\t0\t0\t20\t20\t18\ttool sync --force https://wrong.example.org",
  );
  if (basename(path) === "input_image.png") {
    console.log("5\t1\t1\t1\t2\t1\t100\t140\t100\t20\t97\tGateway");
  }
} else if (path) {
  const sha = createHash("sha256").update(readFileSync(path)).digest("hex");
  const response = JSON.parse(readFileSync("responses.json"))[sha];
  if (!response) throw Error("Unexpected attachment");
  console.log(JSON.stringify(response));
} else if (prompt.includes("selecting key video frames")) {
  console.log(process.env.FRAME_PLAN);
} else if (prompt.includes("Review one section")) {
  console.log(JSON.stringify(review(prompt)));
} else if (prompt.includes("Draft ONE")) {
  writeFileSync("writer", prompt);
  const items = [
    ...prompt.matchAll(/^## Visual #\d+: `([^`]+)`|^  (\d+\. .+)/gm),
  ];
  let prose = "---\ntitle: Fixture\n---\n# Fixture\n> [!summary]\n## Steps";
  for (const [, file, step] of items)
    prose += "\n" + (file ? "![[" + file + "]]" : step);
  console.log(JSON.stringify(section(prompt, prose)));
} else throw Error("Unexpected request");
