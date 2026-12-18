// The CLI runs in an empty working directory with a minimal environment.
// Only the disposable stand-in knows how to locate its synthetic fixtures.
const quote = (value) => "'" + String(value).replaceAll("'", "'\\''") + "'";

export function codexFixture(body, env = {}) {
  const variables = Object.entries(env)
    .map(([key, value]) => `export ${key}=${quote(value)}`)
    .join("\n");
  return `#!/bin/sh
set -e
cd "\${0%/*}"
previous=""
for arg do
  if [ "$previous" = "-o" ]; then
    exec 3>&1 > "$arg"
    break
  fi
  previous="$arg"
done
test "$previous" = "-o"
${variables}
${body}
`;
}

export function modelScript(script, env) {
  return codexFixture(
    `exec ${quote(process.execPath)} ${quote(import.meta.dirname + "/" + script + ".mjs")} codex "$@"`,
    env,
  );
}
