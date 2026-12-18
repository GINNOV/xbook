import { review } from "./draft-model.mjs";
// Offline section writer. It sees only its current prompt and a fault switch.
import { appendFileSync, readFileSync } from "node:fs";

const prompt = readFileSync(0, "utf8");
const { FAULT } = process.env;
function respond() {
  if (prompt.includes("Analyse evidence segments")) {
    return prompt
      .split("Source data follows.\n")[1]
      .trim()
      .split("\n")
      .map((line) => {
        const { id, owned } = JSON.parse(line);
        const findings = [
          ...owned.matchAll(/(term|command|fact)«([^»]+)»/g),
        ].map(([, category, text]) => ({ category, text }));
        return { id, findings };
      });
  }
  if (prompt.includes("Review one section")) {
    appendFileSync("reviews", JSON.stringify(prompt) + "\n");
    const data = JSON.parse(prompt.split("Data: ").at(-1));
    const answer = review(prompt);
    if (
      data.objective === "Prepare" &&
      ["repair", "exhaust", "downstream", "failed-edit"].includes(FAULT)
    ) {
      if (FAULT === "exhaust" || data.lesson.includes("pending snapshot")) {
        Object.assign(answer.teaching.checks[1], {
          passed: false,
          evidence: "Unclear term",
          action: "Explain the staging area",
        });
        answer.repair_from = [0];
        answer.correction =
          "Define the staging area as the changes selected for the next commit.";
      } else if (FAULT === "failed-edit") answer.claims[0] = "unsupported";
    }
    if (
      data.objective === "Use the staging area" &&
      FAULT === "downstream" &&
      data.previous[0].includes("changes selected")
    ) {
      answer.essential_gap = "Changed prerequisite conflicts with example";
    }
    if (data.objective === "Share") {
      if (FAULT === "essential")
        answer.essential_gap = "Missing verified sharing instructions";
      if (FAULT === "incomplete") answer.teaching.checks.pop();
      if (FAULT === "missing-verdict") answer.claims.pop();
      if (FAULT === "unsupported") {
        answer.claims[0] = "unsupported";
        answer.repair_from = [999];
        answer.correction = "Invent a new step";
      }
    }
    return answer;
  }
  appendFileSync("requests", JSON.stringify(prompt) + "\n");
  if (prompt.includes("Plan beginner lesson")) {
    const refs = [...prompt.matchAll(/^(\d+) \w+ /gm)].map((m) => +m[1]);
    if (FAULT === "omit") refs.pop();
    const git = prompt.includes("staging area");
    return {
      example: git ? "hello.txt" : "",
      setup: git ? "Git 2 in a repository" : "",
      sections: git
        ? [refs.slice(0, 2), refs.slice(2, 4), refs.slice(4)]
            .filter((r) => r.length)
            .map((refs, i) => ({
              objective: ["Prepare", "Use the staging area", "Share"][i],
              refs,
            }))
        : [{ objective: "Explore settings", refs }],
    };
  }
  if (!prompt.includes("Draft ONE")) throw Error("Unexpected request");
  const { example, setup, objective, prior } = JSON.parse(
    prompt.match(/^Continuity: (.+)$/m)[1],
  );
  const rows = [...prompt.matchAll(/^\[(\d+)\] \w+ .*?\n(?:\[@.*?\n)?(.+)$/gm)];
  const terms = {};
  const claims = rows.map(([, id, original]) => {
    let line = original;
    if (original === "staging area") {
      terms[original] =
        ["repair", "exhaust", "downstream", "failed-edit"].includes(FAULT) &&
        !prompt.includes("Correction requested")
          ? "a pending snapshot"
          : "the changes selected for the next commit";
      line = "The staging area holds " + terms[original] + ".";
    } else if (original === "git add hello.txt") {
      line = "To select only your edit, run " + original + ".";
    } else if (original.startsWith("Premi")) {
      line =
        "Choose the save button to keep your changes. The Italian screen says “" +
        original +
        "”";
    } else if (
      original.includes("git push") &&
      prompt.includes("explain sharing")
    ) {
      line = "Your teammate cannot see the local commit yet. " + original;
    }
    return [line, [+id]];
  });
  const prose =
    (prior
      ? ""
      : "---\ntitle: Lesson\n---\n# Lesson\n> [!summary] " +
        "Unverified invented summary" +
        "\n") +
    "## " +
    (objective || "News") +
    "\n" +
    claims.map(([line]) => line).join("\n");
  if (
    ["missing-step", "restore"].includes(FAULT) &&
    objective === "Share" &&
    !(FAULT === "restore" && prompt.includes("Correction requested"))
  )
    claims.pop();
  if (FAULT === "term") delete terms["staging area"];
  if (FAULT === "uncited") claims.pop();
  if (FAULT === "ref") claims[0][1] = [999];
  if (FAULT === "literal")
    claims[0][0] = claims[0][0].replace("git add hello.txt", "git add .");
  if (FAULT === "unregistered") claims[0][0] = "Different claim";
  return {
    objective: objective || "News",
    example: FAULT === "drift" && prior ? "other.txt" : example,
    setup,
    prose:
      FAULT === "literal"
        ? prose.replace("git add hello.txt", "git add .")
        : prose,
    claims,
    terms,
    end: claims.at(-1)?.[0].slice(0, 120) ?? "Done",
    ready: FAULT !== "unready",
  };
}

const answer = respond();
console.log(typeof answer === "string" ? answer : JSON.stringify(answer));
