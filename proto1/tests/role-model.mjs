import { section, review } from "./draft-model.mjs";
// Synthetic process boundary. The harness supplies a private audit destination.
import {
  appendFileSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { analyse } from "./evidence-model.mjs";

const [log, tool, ...args] = process.argv.slice(2);
const prompt = readFileSync(0, "utf8");
const value = (flag) => args.includes(flag) && args[args.indexOf(flag) + 1];
appendFileSync(
  log,
  JSON.stringify({
    prompt,
    tool,
    args,
    files: readdirSync("."),
    cwd: process.cwd(),
    inherited: process.env.UNRELATED,
  }) + "\n",
);
console.error("PRIVATE PROVIDER LOG");
const usage = {
  input_tokens: value("--model") === "over-budget" ? 60000 : 60,
  output_tokens: 7,
};
if (tool === "claude") {
  console.log(
    JSON.stringify({
      result: JSON.stringify(review(prompt)),
      is_error: false,
      usage,
    }),
  );
} else {
  let answer;
  if (value("-i")) {
    answer = JSON.stringify({
      visual_description: "fixture",
      cleaned_text: "Demo",
    });
  } else if (prompt.includes("Analyse evidence segments")) {
    answer = JSON.stringify(analyse(prompt));
  } else if (prompt.includes("disciplined research planner")) {
    answer = JSON.stringify({
      pursue: [],
      skip: [],
      reasoning_summary: "No further pages",
    });
  } else if (prompt.includes("Review one section")) {
    answer = JSON.stringify(review(prompt));
  } else {
    answer = "---\ntitle: Fixture\n---\n# Lesson\n> [!summary]\n## Steps\n";
    if (prompt.includes("assets/input_image.png"))
      answer += "![[assets/input_image.png]]\n";
    answer += prompt.includes("beginner walkthrough")
      ? "Beginner lesson"
      : "Standard lesson";
    answer = JSON.stringify(section(prompt, answer));
  }
  console.log("PRIVATE PROVIDER LOG");
  console.log(JSON.stringify({ type: "turn.completed", usage }));
  if (value("--model") !== "missing-answer") writeFileSync(value("-o"), answer);
}
