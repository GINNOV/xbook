// Run the actual Ego Lite script against synthetic DOMs without any network.
import { JSDOM } from "jsdom";
import { appendFileSync, readFileSync, copyFileSync } from "node:fs";
import assert from "node:assert/strict";

const input = readFileSync(0, "utf8");
const log = (line) => appendFileSync("rounds", line + "\n");
function task(name) {
  return {
    page(label) {
      assert.equal(label, "p1");
      return page;
    },
    finish({ keep }) {
      assert.deepEqual(keep, []);
      log("finish " + name);
    },
    handOff() {
      log("hand off");
    },
  };
}

function post(author, id, body) {
  return (
    '<article><a href="/' +
    author +
    "/status/" +
    id +
    '">Today</a>' +
    '<div class="whitespace-pre-wrap" lang="en">' +
    body +
    "</div></article>"
  );
}

let current;
const page = {
  async goto(url) {
    log(url);
    current = process.env.GATED ? "https://x.com/login" : url;
    let html;
    if (url === "https://images.example.org/sample.png") {
      globalThis.document = {
        contentType: "image/png",
        images: [{ naturalWidth: 1, naturalHeight: 1 }],
      };
      return;
    }
    if (url.includes("x.com/")) {
      html =
        post("alice", 1, "Teaser") +
        post("alice", 2, "Details") +
        post("bob", 3, "Alternative") +
        post("alice", 4, "Follow-up") +
        "<h2>Discover more</h2>" +
        post("mallory", 5, "Recommendation");
    } else if (url.includes("youtube.com/")) {
      html =
        '<ytd-watch-flexy video-id="12345678901"><h1 class="ytd-watch-metadata">Testing</h1>' +
        '<div id="description-inline-expander"><yt-attributed-string><a href="/redirect?q=https%3A%2F%2Fdocs.example.org%2Fguide">short...</a></yt-attributed-string></div>' +
        '<transcript-segment-view-model><div aria-hidden="true">0:01</div><span role="text">Example</span></transcript-segment-view-model>' +
        "<ytd-comments>" +
        Array.from(
          { length: 35 },
          (_, i) =>
            '<ytd-comment-thread-renderer><div id="content-text">Comment ' +
            i +
            "</div></ytd-comment-thread-renderer>",
        ).join("") +
        "</ytd-comments></ytd-watch-flexy>";
    } else {
      assert.equal(url, "https://docs.example.org/guide");
      html =
        "<main>Navigation<article>Real documentation https://deeper.example.org/</article>Other text</main>";
    }
    const { window } = new JSDOM("<main>" + html + "</main>", { url });
    Object.defineProperty(window.HTMLElement.prototype, "innerText", {
      get() {
        return this.textContent;
      },
    });
    Object.assign(globalThis, {
      document: window.document,
      Node: window.Node,
      location: window.location,
    });
  },
  fetch(url, { saveAs }) {
    assert.equal(url, current);
    log("browser fetch " + url);
    copyFileSync("sample.png", saveAs);
    return { ok: true };
  },
  url: () => current,
  snapshot: () => "",
  evaluate: (fn, arg) => fn(arg),
  waitForFunction(fn, arg) {
    if (!fn(arg)) throw Error("timeout");
  },
};
globalThis.createTaskSpace = (name) => {
  log("create " + name);
  return task(name);
};
globalThis.useTaskSpace = (name) => {
  log("reuse " + name);
  return task(name);
};
await import(
  "data:text/javascript;base64," + Buffer.from(input).toString("base64")
);
