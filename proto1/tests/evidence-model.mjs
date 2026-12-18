// Extract only supplied material. Neither the answer key nor replay targets
// are available to the evidence analyst.
export function analyse(prompt) {
  return prompt
    .split("Source data follows.\n")[1]
    .trim()
    .split("\n")
    .map((line) => {
      const { id, owned } = JSON.parse(line);
      const findings = [];
      for (const [text] of owned.matchAll(/«[^»]+»/g))
        findings.push({ category: "objective", text });
      for (const [text] of owned.matchAll(/Correction: [^\n]+/g))
        findings.push({ category: "correction", text });
      for (const [text] of owned.matchAll(
        /^\[[\d:]+\] (?:Topic: )?Screen:.*$/gm,
      ))
        findings.push({ category: "visual_cue", text });
      return { id, findings };
    });
}
if (import.meta.main) {
  const { readFileSync } = await import("node:fs");
  console.log(JSON.stringify(analyse(readFileSync(0, "utf8"))));
}
