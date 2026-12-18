// Never claim a space or operate a page opened by the reader.
class OwnershipError extends Error {}

async function ownedSpace(name) {
  return verifyOwner(await useTaskSpace(name), name);
}

async function verifyOwner(task, name) {
  if (
    task.ownership !== "agent" ||
    (task.name !== undefined && task.name !== name)
  )
    throw new OwnershipError("Browser ownership lost");
  const tabs = await task.tabs();
  if (
    !tabs.some((t) => t.label === "p1" && t.openedBy === "agent") ||
    tabs.some((t) => t.openedBy !== "agent")
  ) {
    throw new OwnershipError("Page ownership lost");
  }
  return task;
}

// Only a successful inventory can prove absence. A failed useTaskSpace,
// including a race after listing, never authorizes creation.
async function checkSpace(name, action, receipt) {
  const fs = await import("node:fs/promises");
  const dir = (await import("node:path")).dirname(receipt);
  async function checkCancellation() {
    if ((await fs.readdir(dir)).includes("command-1.json"))
      throw Error("Cancelled");
  }
  async function verify() {
    if (action !== "finish" && typeof listTaskSpaces === "function") {
      const spaces = await listTaskSpaces();
      if (
        !Array.isArray(spaces) ||
        spaces.some((space) => typeof space?.name !== "string")
      )
        return "unknown";
      const matches = spaces.filter((space) => space.name === name);
      if (matches.length > 1) return "unknown";
      if (!matches.length) {
        if (action !== "replace") return "missing";
        await checkCancellation();
        // The persisted run name is unique. Never pick another on collision.
        await verifyOwner(await createTaskSpace(name), name);
        return "owned";
      } else if (matches[0].ownership !== "agent") {
        return "ownership";
      }
    }
    const task = await ownedSpace(name);
    await checkCancellation();
    if (action === "finish") await task.finish({ keep: [] });
    return "owned";
  }
  const status = await verify().catch((error) => {
    if (error instanceof OwnershipError) return "ownership";
    if (/sign[ -]?in|consent|access.required/i.test(error?.message))
      return "access";
    return "unknown";
  });
  await fs.writeFile(receipt, status, { flag: "wx" });
}
