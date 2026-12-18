import { section, review } from "./draft-model.mjs";
import { analyse } from "./evidence-model.mjs";
// No browser or provider is connected. Exercise the embedded cooperative wait
// and ownership checks, injecting protocol faults only at the child boundary.
import {
  readFileSync,
  appendFileSync,
  writeFileSync,
  renameSync,
  existsSync,
} from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
const log = (line) => appendFileSync("trace", line + "\n");
const mode = readFileSync("mode", "utf8");
const tool = process.argv[2];
if (mode === "noise") {
  // The model fixture reserves stdout for the answer and fd 3 for CLI logs.
  for (const fd of [2, tool === "codex" ? 3 : 1])
    writeFileSync(fd, " ".repeat(512 * 1024));
}
const input = readFileSync(0, "utf8");
if (mode === tool) {
  log("stalled " + tool);
  await sleep(45000);
}
if (tool === "tesseract") {
  console.log("header");
} else if (tool === "codex") {
  log("model");
  if (input.includes("Analyse evidence segments")) {
    console.log(JSON.stringify(analyse(input)));
  } else if (input.includes("selecting key video frames")) {
    console.log(
      JSON.stringify({
        frames:
          mode === "ready" ? [] : [{ timestamp_sec: 20, reason: "fixture" }],
      }),
    );
  } else if (input.includes("Review one section")) {
    console.log(JSON.stringify(review(input)));
  } else if (input.includes("inspecting a real bookmarked image")) {
    console.log('{"visual_description":"Fixture","cleaned_text":"Synthetic"}');
  } else {
    console.log(
      JSON.stringify(
        section(
          input,
          "---\ntitle: Fixture\n---\n# Test\n> [!summary]\n## Source",
        ),
      ),
    );
  }
} else {
  const match = input.match(/^const request = (.*);/);
  const request = match && JSON.parse(match[1]);
  const run = () =>
    import(
      "data:text/javascript;base64," + Buffer.from(input).toString("base64")
    );
  globalThis.useTaskSpace = async (name) => {
    if (mode === "checking") {
      log("checking ownership");
      await sleep(350);
    }
    log("reuse " + name);
    const { navigationFixture } = await import("./navigation-fixture.mjs");
    return {
      ownership: mode === "takeover" ? "agentDelegatedToUser" : "agent",
      tabs: () => [
        { label: "p1", openedBy: mode === "reader" ? "unknown" : "agent" },
      ],
      finish: () => log("finish " + name),
      page: () => {
        const page = {
          evaluate(fn, arg) {
            if (arg?.seconds !== undefined) {
              log("wait");
              return { status: "ad" };
            }
          },
          url: () => request.url,
        };
        navigationFixture(page);
        return page;
      },
    };
  };
  if (!request) {
    await run();
  } else {
    const { id, dir, action, name } = request;
    log(action.type + " " + name);
    let seq = 0;
    function emit(type, fields = {}) {
      const file = dir + "/event-" + ++seq + ".json";
      writeFileSync(
        file + ".tmp",
        JSON.stringify({ id, seq, event: { type, ...fields } }),
      );
      renameSync(file + ".tmp", file);
    }
    if (action.type === "youtube") {
      emit("running");
      emit("saved", {
        value: {
          title: "Test",
          channel: "Fixture",
          duration: 60,
          description: "Synthetic evidence",
          transcript: ["[0:20] Fixture"],
          comments: [],
        },
      });
      emit("completed");
    } else if (mode === "pause") {
      await run();
    } else {
      emit("running");
      if (mode === "duplicate") emit("running");
      else if (mode === "consent")
        emit("failed", { error: "Consent required", stopped: true });
      else if (mode === "late") {
        while (!existsSync(dir + "/command-1.json")) await sleep(10);
        writeFileSync(action.path, "late");
        emit("saved", { value: true });
        emit("completed");
      } else {
        log("stalled browser");
        await sleep(45000);
      }
    }
  }
}
