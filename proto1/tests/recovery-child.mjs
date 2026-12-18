// Process boundary for the restart replay. Only synthetic task spaces exist.
import assert from "node:assert/strict";
import {
  appendFileSync,
  existsSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { analyse } from "./evidence-model.mjs";
import { section, review } from "./draft-model.mjs";
import { navigationFixture } from "./navigation-fixture.mjs";

const log = (event) => appendFileSync("trace", event + "\n");
const mode = readFileSync("mode", "utf8");
const input = readFileSync(0, "utf8");
const guide = "https://docs.example.org/guide";

if (process.argv[2] === "codex") {
  function answer(role, data) {
    log("model " + role);
    console.log(JSON.stringify(data));
  }
  if (input.includes("Analyse evidence segments")) {
    answer(
      input.includes("Original link:") ? "linked" : "overview",
      analyse(input),
    );
  } else if (input.includes("disciplined research planner")) {
    answer("planner", {
      pursue: [{ url: guide, reason: "Setup", what_to_extract: "Install" }],
      skip: [],
      reasoning_summary: "Read guide",
    });
  } else if (input.includes("Review one section")) {
    answer("review", review(input));
  } else {
    answer("writer", section(input, "## Source\nExample"));
  }
} else {
  const match = input.match(/^const request = (.*);/);
  const request = match && JSON.parse(match[1]);
  const { action, name, dir, id } = request ?? {};
  if (request) log("capture " + action.type + " " + id.operation);
  let seq = 0;
  function emit(type, fields = {}) {
    const file = dir + "/event-" + ++seq + ".json";
    writeFileSync(
      file + ".tmp",
      JSON.stringify({ id, seq, event: { type, ...fields } }),
    );
    renameSync(file + ".tmp", file);
  }
  if (request && mode === "seed") {
    emit("running");
    if (action.type === "resource") {
      emit("failed", { error: "fixture interruption", stopped: true });
    } else {
      if (action.type === "youtube") {
        writeFileSync("space", name, { flag: "wx" });
        emit("saved", {
          value: {
            title: "Test",
            channel: "Fixture",
            duration: 60,
            thumbnail: "https://images.example.org/thumb.jpg",
            transcript: ["[0:20] Fixture"],
            description: guide,
            comments: [{ author: "Lee", text: "Example", pinned: false }],
          },
        });
      } else {
        assert.equal(action.type, "image");
        const image = readFileSync("thumb.jpg");
        writeFileSync(action.path, image);
        emit("saved", { value: image.length });
      }
      emit("completed");
    }
  } else {
    const ownership = ["takeover", "race"].includes(mode)
      ? "agentDelegatedToUser"
      : "agent";
    globalThis.listTaskSpaces = () => {
      log("inventory");
      if (mode === "unknown") throw Error("not found");
      if (mode === "malformed") return [null];
      if (mode === "offline") process.exit(1);
      if (mode === "access") throw Error("Sign-in or consent required");
      if (mode === "race" && !existsSync("space")) {
        writeFileSync("space", readFileSync("original-space"));
        return [];
      }
      if (!existsSync("space")) return [];
      const space = { name: readFileSync("space", "utf8"), ownership };
      return mode === "ambiguous" ? [space, space] : [space];
    };
    globalThis.createTaskSpace = (name) => {
      log("create " + name);
      writeFileSync("space", name, { flag: "wx" });
      if (mode === "interrupt") process.exit(1);
      return globalThis.useTaskSpace(name);
    };
    globalThis.useTaskSpace = (name) => {
      log("use " + name);
      if (mode === "lookup") throw Error("not found");
      assert.equal(readFileSync("space", "utf8"), name);
      return {
        ownership,
        tabs: () => [
          { label: "p1", openedBy: mode === "reader" ? "unknown" : "agent" },
        ],
        finish: () => log("finish"),
        page() {
          assert.equal(request.create, false);
          assert.equal(request.url, guide);
          const page = {
            url: () => guide,
            evaluate: (fn, arg) => fn(arg),
            async render(url) {
              log("retrieve " + url);
              const { JSDOM } = await import("jsdom");
              const { window } = new JSDOM(
                "<article>Install the example tool.</article>",
                { url },
              );
              globalThis.document = window.document;
              globalThis.location = window.location;
            },
          };
          navigationFixture(page);
          return page;
        },
      };
    };
    await import(
      "data:text/javascript;base64," + Buffer.from(input).toString("base64")
    );
  }
}
