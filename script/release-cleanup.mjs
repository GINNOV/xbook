import { execFileSync } from "node:child_process";
import { existsSync, linkSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import path from "node:path";

const [mode, pr, ...args] = process.argv.slice(2);
const number = /^[1-9]\d*$/;
const sha = /^[a-f0-9]{40}$/;
const repository = "GINNOV/xbook";
const run = (bin, argv) => execFileSync(bin, argv, { encoding: "utf8" }).trim();
const git = (...argv) => run("git", argv);
const gh = (...argv) => JSON.parse(run("gh", [...argv, "--repo", repository]));

function tip(branch, remote) {
  const ref = "refs/heads/" + branch;
  if (remote) return git("ls-remote", "--refs", "origin", ref).split(/\s/)[0] || null;
  const rows = git("for-each-ref", "--format=%(refname) %(objectname)", ref).split("\n");
  return rows.find(row => row.startsWith(ref + " "))?.split(" ")[1] ?? null;
}

function included(tipSha, head) {
  try {
    git("merge-base", "--is-ancestor", tipSha, head);
    return true;
  } catch (error) {
    if (error.status === 1) return false;
    throw error;
  }
}

function pin(ref, oid) {
  if (!sha.test(oid)) throw new Error("Invalid recovery object.");
  const found = git("for-each-ref", "--format=%(objectname)", ref);
  if (!found) git("update-ref", ref, oid, "0".repeat(40));
  else if (found !== oid) throw new Error("Recovery reference changed: " + ref);
}

function main() {
  if (!number.test(pr) || !["record", "plan", "apply"].includes(mode) ||
      (mode === "record" && (!args.length || args.some(n => !number.test(n)))) ||
      (mode === "plan" && args.length) ||
      (mode === "apply" && (args.length !== 1 || !sha.test(args[0])))) {
    throw new Error("Usage: record PR ISSUE... | plan PR | apply PR DELIVERED_SHA");
  }
  for (const flags of [[], ["--push"]]) {
    const urls = git("remote", "get-url", ...flags, "--all", "origin").split(/\r?\n/);
    if (urls.length !== 1 || !/^(?:git@github\.com:|https:\/\/github\.com\/|ssh:\/\/git@github\.com\/)GINNOV\/xbook(?:\.git)?$/i.test(urls[0])) {
      throw new Error("Expected one GINNOV/xbook origin for fetch and push.");
    }
  }
  const pull = gh("pr", "view", pr, "--json", "state,baseRefName,baseRefOid,headRefOid,mergeCommit,isCrossRepository");
  const head = pull.headRefOid;
  if (pull.baseRefName !== "main" || !sha.test(head) || pull.isCrossRepository) {
    throw new Error("Expected a release PR within GINNOV/xbook targeting main.");
  }
  const common = git("rev-parse", "--path-format=absolute", "--git-common-dir");
  const directory = path.join(common, "xbook-releases", pr);
  const manifest = path.join(directory, head + ".json");
  const namespace = "refs/xbook-releases/" + pr + "/" + head;
  if (mode === "record") {
    if (pull.state !== "OPEN") throw new Error("Record the reviewed PR before squash.");
    if (!sha.test(pull.baseRefOid)) throw new Error("Missing release base.");
    const issues = [...new Set(args)].sort();
    const tasks = issues.map(issue => {
      const branch = "issue-" + issue;
      return { issue, local: tip(branch, false), remote: tip(branch, true) };
    });
    const data = { repository, pr, base: pull.baseRefOid, head, tasks };
    const json = JSON.stringify(data, null, 2) + "\n";
    if (existsSync(manifest) && readFileSync(manifest, "utf8") !== json) {
      throw new Error("Existing snapshot differs. Retain the original references and review manually.");
    }
    pin(namespace + "/release", head);
    pin(namespace + "/base", data.base);
    for (const task of tasks) {
      for (const side of ["local", "remote"]) {
        if (task[side]) pin(namespace + "/" + task.issue + "/" + side, task[side]);
      }
    }
    mkdirSync(directory, { recursive: true });
    if (!existsSync(manifest)) {
      const temp = path.join(directory, randomUUID());
      writeFileSync(temp, json, { flag: "wx" });
      try { linkSync(temp, manifest); } finally { unlinkSync(temp); }
    }
    console.log("Recorded", manifest);
    return;
  }
  const data = JSON.parse(readFileSync(manifest, "utf8"));
  const landed = pull.mergeCommit?.oid;
  if (pull.state !== "MERGED" || !sha.test(landed) || data.head !== head ||
      data.repository !== repository || data.pr !== pr ||
      git("rev-parse", landed + "^{tree}") !== git("rev-parse", head + "^{tree}")) {
    throw new Error("Landed release content must match the reviewed snapshot. Fetch the merged PR first.");
  }
  if (mode === "apply" && args[0] !== landed) throw new Error("Delivered SHA differs from the merged PR.");
  for (const task of data.tasks) {
    if (!number.test(task.issue)) throw new Error("Invalid issue in snapshot.");
    const branch = "issue-" + task.issue;
    const ref = "refs/heads/" + branch;
    const occupied = git("worktree", "list", "--porcelain", "-z").split("\0").includes("branch " + ref);
    const open = gh("pr", "list", "--state", "open", "--head", branch, "--limit", "1", "--json", "number");
    if (occupied || open.length) {
      console.log("Keep", branch, occupied ? "(attached worktree)" : "(open PR)");
      continue;
    }
    const live = { local: tip(branch, false), remote: tip(branch, true) };
    if (Object.keys(live).some(side => live[side] && live[side] !== task[side])) {
      console.log("Keep", branch, "(branch changed since recording)");
      continue;
    }
    for (const side of ["remote", "local"]) {
      const recorded = task[side];
      const current = live[side];
      if (!current) { console.log("Absent", side, branch); continue; }
      if (!recorded || current !== recorded ||
          git("rev-parse", namespace + "/" + task.issue + "/" + side) !== recorded ||
          !included(recorded, head)) {
        console.log("Keep", side, branch, "(changed or inclusion unproven)");
        continue;
      }
      if (mode === "apply") {
        if (side === "remote") git("push", "--force-with-lease=" + ref + ":" + recorded, "origin", ":" + ref);
        else git("update-ref", "-d", ref, recorded);
        if (tip(branch, side === "remote")) throw new Error("Ref still present: " + branch);
      }
      console.log(mode === "apply" ? "Retired" : "Would retire", side, branch);
    }
  }
}

try { main(); } catch (error) { console.error(error.message); process.exitCode = 1; }
