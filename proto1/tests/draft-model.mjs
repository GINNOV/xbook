// Process-boundary fixtures for tests concerned with other pipeline stages.
export function section(prompt, prose) {
  const refs = [...prompt.matchAll(/^\[(\d+)\] \w+ /gm)].map((m) => +m[1]);
  return {
    objective: "Lesson",
    example: "",
    setup: "",
    prose,
    claims: [[prose.split("\n").findLast(Boolean), refs]],
    terms: {},
    end: "Done",
    ready: true,
  };
}

if (import.meta.main) {
  const { readFileSync } = await import("node:fs");
  const prose =
    "---\ntitle: Example\n---\n# Test\n> [!summary]\n> - Example\n## Source\n" +
    (process.env.EXTRA ?? "");
  console.log(JSON.stringify(section(readFileSync(0, "utf8"), prose)));
}
