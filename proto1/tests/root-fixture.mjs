import { execFileSync } from "node:child_process";
import { mkdirSync, realpathSync } from "node:fs";
import { join } from "node:path";

export const cli = join(import.meta.dirname, "../target/debug/proto1");
export const prefix = "Shared team/Lezioni 📚/XBook";

export function setupRoot(cwd) {
  const local = realpathSync(cwd);
  const root = join(local, "Synthetic vault", prefix);
  mkdirSync(root, { recursive: true });
  execFileSync(cli, ["setup", "--xbook-root", root, "--vault-prefix", prefix], {
    cwd,
    env: { XBOOK_CONFIG_DIR: local },
  });
  return root;
}

export function localConfig(cwd) {
  return { XBOOK_CONFIG_DIR: realpathSync(cwd) };
}
