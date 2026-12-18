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
  if (prompt.includes("Check the entire note")) return "VERDICT: PASS";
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
      terms[original] = "the changes selected for the next commit";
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
        (objective || "Update") +
        "\n") +
    "## " +
    (objective || "News") +
    "\n" +
    claims.map(([line, [i]]) => line + " [" + i + "]").join("\n");
  if (FAULT === "term") delete terms["staging area"];
  if (FAULT === "uncited") claims.pop();
  if (FAULT === "ref") claims[0][1] = [999];
  if (FAULT === "literal") claims[0][0] = "git add .";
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
    end: claims.at(-1)[0].slice(0, 120),
    ready: FAULT !== "unready",
  };
}

const answer = respond();
console.log(typeof answer === "string" ? answer : JSON.stringify(answer));
