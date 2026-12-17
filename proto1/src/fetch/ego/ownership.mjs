// Re-open only a space still assigned to the agent. Never claim a space or
// operate a page opened by the reader.
async function ownedSpace(name) {
  const task = await useTaskSpace(name);
  if (task.ownership !== "agent") throw Error("Browser ownership lost");
  const tabs = await task.tabs();
  if (
    !tabs.some((t) => t.label === "p1" && t.openedBy === "agent") ||
    tabs.some((t) => t.openedBy !== "agent")
  ) {
    throw Error("Page ownership lost");
  }
  return task;
}
