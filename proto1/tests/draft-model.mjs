// Process-boundary fixtures for tests concerned with other pipeline stages.
export function section(prompt, prose) {
  const refs = [...prompt.matchAll(/^\[(\d+)\] \w+ /gm)].map((m) => +m[1]);
  const body = prose
    .slice(prose.indexOf("## "))
    .split("\n")
    .slice(1)
    .filter(Boolean);
  for (const [, path] of prompt.matchAll(/^## Visual #\d+: `([^`]+)`/gm)) {
    const embed = "![[" + path + "]]";
    if (!body.includes(embed)) body.push(embed);
  }
  if (!body.length) body.push("Example");
  return {
    objective: "Lesson",
    example: "",
    setup: "",
    prose: [prose.split("\n").find((l) => l.startsWith("## ")), ...body].join(
      "\n",
    ),
    claims: body.map((line) => [line, refs]),
    terms: {},
    end: "Done",
    ready: true,
  };
}

export function review(prompt) {
  const { claims, gaps } = JSON.parse(prompt.split("Data: ").at(-1));
  return {
    claims: claims.map(() => "supported"),
    teaching: {
      checks:
        "accuracy completeness readability reproducibility visuals currency organisation attribution safety"
          .split(" ")
          .map((dimension) => ({
            dimension,
            passed: true,
            evidence: "Fixture",
            action: "",
          })),
      nonessential_gaps: gaps,
    },
    essential_gap: "",
    repair_from: [],
    correction: "",
  };
}

if (import.meta.main) {
  const { readFileSync } = await import("node:fs");
  const prose =
    "---\ntitle: Example\n---\n# Test\n> [!summary]\n> - Example\n## Source\n" +
    (process.env.EXTRA ?? "");
  const input = readFileSync(0, "utf8");
  if (input.includes("Review one section")) {
    console.log(
      process.env.REVIEW === "WARN" ? "WARN" : JSON.stringify(review(input)),
    );
  } else console.log(JSON.stringify(section(input, prose)));
}
