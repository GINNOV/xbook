import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import path from "node:path";

function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trimEnd();
}

const repo = git("rev-parse", "--show-toplevel");
const origin = git("remote", "get-url", "origin");
if (!/^(?:git@github\.com:|https:\/\/github\.com\/|ssh:\/\/git@github\.com\/)GINNOV\/xbook(?:\.git)?$/i.test(origin)) {
  throw new Error("Run setup from the GINNOV/xbook primary clone.");
}
const common = path.resolve(git("rev-parse", "--path-format=absolute", "--git-common-dir"));
if (common !== path.join(path.resolve(repo), ".git")) throw new Error("Use the primary clone.");
const root = path.join(path.dirname(repo), "worktrees", "Xbook");
git("fetch", "origin");
mkdirSync(root, { recursive: true });

for (const name of ["pm-manager", "merger", "verification-1", "merge-main"]) {
  const destination = path.join(root, name);
  const records = git("worktree", "list", "--porcelain", "-z").split("\0\0");
  const existing = records.map(record => record.split("\0")).find(fields =>
    path.resolve(fields[0].slice("worktree ".length)) === destination
  );
  if (existing) {
    const expected = name === "verification-1" ? "branch refs/heads/verification-1" : "detached";
    if (!existing.includes(expected) || existing.some(field => field.startsWith("prunable"))) {
      throw new Error("Inspect existing worktree at " + destination);
    }
    if (!existing.some(field => /^locked(?: |$)/.test(field))) {
      git("worktree", "lock", "--reason", "Permanent XBook " + name, destination);
    }
  } else {
    let source = ["--detach", destination, "origin/main"];
    if (name === "verification-1") {
      const refs = git("for-each-ref", "--format=%(refname)", "refs/heads/verification-1", "refs/remotes/origin/verification-1").split("\n");
      source = refs.includes("refs/heads/verification-1") ? [destination, name] :
        ["-b", name, destination, refs.includes("refs/remotes/origin/verification-1") ? "origin/verification-1" : "origin/main"];
    }
    git("worktree", "add", "--lock", "--reason", "Permanent XBook " + name, ...source);
  }
  console.log(name, git("-C", destination, "rev-parse", "--short", "HEAD"), destination);
}
