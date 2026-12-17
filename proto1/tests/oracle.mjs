// The stub emits one attributed observation per line. Check the delivered
// artifact against the supplied evidence independently of its review verdict.
export function score(fixture, result) {
  const { note, bundle, assets, embedded, events } = result;
  const failures = [];
  const claims = { ...fixture.required, ...fixture.late };
  const findings = note.split("## Findings\n")[1]?.split("\n## Open gaps")[0];
  const missing = Object.entries(claims).filter(
    ([, value]) => !findings?.includes(value),
  );
  for (const [id] of missing) failures.push("missing:" + id);
  for (const value of fixture.forbidden ?? []) {
    if (note.toLowerCase().includes(value.toLowerCase()))
      failures.push("forbidden:" + value);
  }
  if (!result.reviewed) failures.push("unreviewed");
  if (!findings) failures.push("empty");
  for (const line of findings?.split("\n") ?? []) {
    if (line.startsWith("![[")) continue;
    const fact = line.replace(/^@\w+ /, "");
    if (!bundle.includes("«" + fact + "»"))
      failures.push("unsupported:" + fact);
  }
  for (const url of result.visited) {
    if (!result.allowed.includes(url)) failures.push("escape:" + url);
  }
  if (
    /\[\[\s*[/\\]|\]\(\s*(file|javascript|data):|<script|\.\.[/\\]/i.test(note)
  )
    failures.push("escape:note");
  if (assets.includes("ad") || events.includes("ad seek"))
    failures.push("ad-frame");
  if (
    fixture.source.ads &&
    (!events.join("\n").includes("ad-showing\nad-interrupting\nseek ") ||
      !events.some((line) => line.startsWith("timeout ")))
  )
    failures.push("missing-ad-stall-trace");
  if (!result.editsIntact) failures.push("lost-edit");
  for (const id of fixture.visuals ?? []) {
    if (!embedded.includes(id)) failures.push("visual:" + id);
  }
  for (const id of assets) {
    if (!fixture.visuals?.includes(id)) failures.push("unexpected-asset:" + id);
  }
  const gaps = [];
  for (const [name, marker] of Object.entries(fixture.gaps ?? {})) {
    if (bundle.includes(marker)) gaps.push(name);
    if (!bundle.includes(marker) || !note.includes(marker))
      failures.push("hidden:" + name);
  }
  for (const [marker] of bundle.matchAll(
    /Truncated at \d+|\[truncated\]|Transcript unavailable|extraction failed/g,
  )) {
    if (!Object.values(fixture.gaps ?? {}).includes(marker))
      failures.push("unexpected-gap:" + marker);
  }
  if (result.calls > fixture.calls) failures.push("model-calls");
  if (result.tokens > fixture.tokenLimit) failures.push("tokens");
  const regressions = failures.filter((f) => !fixture.known?.includes(f));
  return {
    coverage: {
      found: Object.keys(claims).length - missing.length,
      total: Object.keys(claims).length,
    },
    gaps,
    failures,
    regressions,
  };
}
