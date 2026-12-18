// Run the actual Ego Lite script against synthetic DOMs without any network.
import { installPlayer } from "./player-fixture.mjs";
import { navigationFixture } from "./navigation-fixture.mjs";
import { JSDOM } from "jsdom";
import { appendFileSync, readFileSync } from "node:fs";
import assert from "node:assert/strict";

const source = process.env.BENCHMARK
  ? JSON.parse(readFileSync("source.json", "utf8"))
  : null;
function timing(stage, ms) {
  if (source) appendFileSync("metrics", JSON.stringify({ stage, ms }) + "\n");
}

const raw = readFileSync(0, "utf8");
const request = raw.match(/^const request = (.*);/);
const action = request && JSON.parse(request[1]).action;
const input =
  action?.type === "frame"
    ? "const performance = {now: () => globalThis.frameClock.now()}; const setTimeout = (...args) => globalThis.frameClock.sleep(...args);\n" +
      raw
    : raw;
const log = (line) => appendFileSync("rounds", line + "\n");
function task(name) {
  return {
    get ownership() {
      return globalThis.lostOwnership ? "reader" : "agent";
    },
    tabs: () => [{ label: "p1", openedBy: "agent" }],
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

function post(author, id, body, quote) {
  return (
    '<article><a href="/' +
    author +
    "/status/" +
    id +
    '"><time>Today</time></a>' +
    '<div class="whitespace-pre-wrap" lang="en">' +
    body +
    "</div>" +
    (quote ? post(...quote) : "") +
    "</article>"
  );
}

const duration = 4110;

function segment(seconds, text) {
  const clock = new Date(seconds * 1000).toISOString().slice(11, 19);
  return `<transcript-segment-view-model><div aria-hidden="true">${clock}</div><span role="text">${text}</span></transcript-segment-view-model>`;
}

function transcript() {
  if (source?.rows)
    return source.rows
      .map(({ seconds, text }) => segment(seconds, text))
      .join("");
  // Fixed recovery controls also need real caption rows at the pinned times.
  const pinned = process.env.FRAME_PLAN
    ? JSON.parse(process.env.FRAME_PLAN).frames.map((f) => f.timestamp_sec)
    : JSON.parse(process.env.REPLAY || "[]");
  if (process.env.PLAYER)
    return pinned.map((s) => segment(s, "Chapter demo")).join("");
  const count = 581;
  const chapters = new Map(
    pinned.map((s) => [Math.round((s * count) / duration), s]),
  );
  // Include the Markdown heading, paragraph separators and final newline.
  const rowChars = 63_266 - "# Transcript\n\n".length - 2 * (count - 1) - 1;
  return Array.from({ length: count }, (_, i) => {
    const seconds = chapters.get(i) ?? Math.floor((i * duration) / count);
    const width = Math.floor(rowChars / count) + Number(i < rowChars % count);
    const text = (
      chapters.has(i)
        ? (seconds === pinned[0] ? "" : "Topic: ") + "Screen: Git demonstration"
        : i === 0 && source?.exercise
          ? source.exercise
          : `Git lesson ${i + 1}. Create a branch, stage the changes, commit and inspect the history.`
    ).padEnd(width - "[00:00:00] ".length, ".");
    return segment(seconds, text);
  }).join("");
}

let current;
let evaluate = (fn, arg) => fn(arg);
const page = {
  async render(url) {
    log(url);
    current = url;
    let html;
    if (url === "https://images.example.org/sample.png") {
      globalThis.location = new URL(url);
      globalThis.document = {
        title: "",
        querySelector: () => null,
        contentType: "image/png",
        images: [{ naturalWidth: 1, naturalHeight: 1 }],
      };
      return;
    }
    if (process.env.GATED) html = '<input type="password">';
    else if (source?.pages && Object.hasOwn(source.pages, url)) {
      html = `<div id="readme"><article>${source.pages[url]}</article></div>`;
    } else if (source?.posts && url.includes("x.com/")) {
      html =
        source.posts
          .map(([author, text, quote], i) => post(author, i + 1, text, quote))
          .join("") +
        "<h2>Discover more</h2>" +
        post("mallory", 90, "«Recommendation»");
    } else if (url.includes("x.com/")) {
      html =
        post("alice", 1, "Teaser") +
        post("alice", 2, "Details") +
        post("bob", 3, "Alternative") +
        post("alice", 4, "Follow-up") +
        "<h2>Discover more</h2>" +
        post("mallory", 5, "Recommendation");
    } else if (url.includes("youtube.com/")) {
      const replay = source?.replay || process.env.FRAME_PLAN;
      const links = replay
        ? ["guide", "branches", "remotes"]
        : source
          ? []
          : ["guide"];
      html =
        '<ytd-watch-flexy video-id="12345678901"><h1 class="ytd-watch-metadata">Testing</h1>' +
        '<div id="description-inline-expander"><yt-attributed-string>' +
        (source?.description ?? "") +
        links
          .map(
            (path, i) =>
              `<a href="/redirect?q=https%3A%2F%2Fdocs.example.org%2F${path}">short${i}...</a>`,
          )
          .join(" ") +
        "</yt-attributed-string></div>" +
        (replay || source?.rows
          ? '<meta itemprop="duration" content="PT1H8M30S"><div id="movie_player"><video></video><div class="ytp-ad-module"></div></div>' +
            transcript()
          : '<transcript-segment-view-model><div aria-hidden="true">0:01</div><span role="text">Example</span></transcript-segment-view-model>') +
        "<ytd-comments>" +
        (source?.commentsHtml ??
          Array.from(
            { length: 35 },
            (_, i) =>
              '<ytd-comment-thread-renderer><div id="content-text">Comment ' +
              i +
              "</div></ytd-comment-thread-renderer>",
          ).join("")) +
        "</ytd-comments></ytd-watch-flexy>";
    } else {
      assert.match(
        url,
        /^https:\/\/docs\.example\.org\/(guide|branches|remotes)$/,
      );
      html = `<main>Navigation<article>Real documentation ${url} https://deeper.example.org/</article>Other text</main>`;
    }
    const { window } = new JSDOM("<main>" + html + "</main>", { url });
    if (window.document.querySelector("video"))
      evaluate = installPlayer(window, action, source, log, timing);
    if (source?.media)
      for (const img of window.document.images)
        Object.defineProperties(img, {
          currentSrc: { value: img.src },
          naturalWidth: { value: 800 },
          naturalHeight: { value: 180 },
        });
    window.HTMLElement.prototype.scrollIntoView = () => {};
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
  bytes() {
    log("browser response " + current);
    return readFileSync("sample.png");
  },
  url: () => current,
  snapshot: () => "",
  evaluate: (fn, arg) => evaluate(fn, arg),
  waitForFunction(fn, arg) {
    if (!fn(arg)) throw Error("timeout");
  },
};
const target = request && JSON.parse(request[1]).url;
navigationFixture(page, source?.navigation?.[target]);
globalThis.createTaskSpace = (name) => {
  timing("browserStartup", performance.now());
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
