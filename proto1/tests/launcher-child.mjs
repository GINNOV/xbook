import { section, review } from "./draft-model.mjs";
import { analyse } from "./evidence-model.mjs";
// Disposable launcher probe. Stand in for Ego and Codex at their process boundaries.
import {
  readFileSync,
  writeFileSync,
  renameSync,
  existsSync,
  appendFileSync,
} from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

const script = readFileSync(0, "utf8");
const log = (message) => appendFileSync("trace", message + "\n");
if (process.argv[2] === "codex") {
  if (script.includes("Analyse evidence segments")) {
    console.log(JSON.stringify(analyse(script)));
  } else if (script.includes("selecting key video frames")) {
    console.log(
      JSON.stringify({
        frames: [20, 40].map((timestamp_sec) => ({
          timestamp_sec,
          reason: "demo",
        })),
      }),
    );
  } else if (script.includes("Inspect this real video frame")) {
    console.log('{"keep":true,"answer":"Git demo"}');
  } else if (script.includes("Review one section")) {
    console.log(JSON.stringify(review(script)));
  } else {
    console.log(
      JSON.stringify(
        section(script, "---\ntitle: Git\n---\n# Git\n> [!summary]\n## Source"),
      ),
    );
  }
} else if (!script.startsWith("const request = ")) {
  globalThis.useTaskSpace = () => ({
    ownership: "agent",
    tabs: () => [{ label: "p1", openedBy: "agent" }],
    finish: () => log("finish"),
  });
  await import(
    "data:text/javascript;base64," + Buffer.from(script).toString("base64")
  );
} else {
  const { dir, id, action } = JSON.parse(
    script.match(/^const request = (.*);/)[1],
  );
  let seq = 0;
  function emit(type, fields = {}) {
    const file = dir + "/event-" + ++seq + ".json";
    writeFileSync(
      file + ".tmp",
      JSON.stringify({ id, seq, event: { type, ...fields } }),
    );
    renameSync(file + ".tmp", file);
  }
  emit("running");
  if (action.type === "youtube") {
    log("youtube " + action.limit);
    emit("saved", {
      value: {
        title: "Practical Git tutorial",
        channel: "Fixture",
        duration: 60,
        description:
          "0:00 Setup\n0:12 Branches\nhttps://docs.example.org/guide",
        transcript: ["[0:20] Create a branch", "[0:40] Chapter history"],
        comments: [],
      },
    });
    emit("completed");
  } else if (action.type === "frame" && process.env.WAIT) {
    // Advance a synthetic 45 s player wait in 250 ms slices. The parent
    // measures actual wall time separately, including the late child response.
    let now = 0;
    while (now < 45000 && !existsSync(dir + "/command-1.json")) {
      emit("heartbeat", { player: { state: "buffering", actual: 18.25 } });
      if (!now) log("waiting");
      await sleep(20);
      now += 250;
    }
    const { command } = JSON.parse(
      readFileSync(dir + "/command-1.json", "utf8"),
    );
    await sleep(320);
    if (command === "pause") {
      emit("paused", { command: 1 });
      while (!existsSync(dir + "/command-2.json")) await sleep(5);
      emit("cancelled", { command: 2 });
    } else {
      emit("cancelled", { command: 1 });
    }
  } else if (action.type === "frame") {
    writeFileSync(action.path, readFileSync("frame.jpg"));
    emit("saved", {
      value: { status: "captured", actual: action.seconds, wait_ms: 0 },
    });
    emit("completed");
  } else {
    throw Error("Unexpected link follow");
  }
}
