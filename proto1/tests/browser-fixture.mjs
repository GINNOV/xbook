// Run the actual Ego Lite script against synthetic DOMs without any network.
import { navigationFixture } from "./navigation-fixture.mjs";
import { JSDOM } from "jsdom";
import { appendFileSync, readFileSync, existsSync } from "node:fs";
import assert from "node:assert/strict";

const source = process.env.BENCHMARK
  ? JSON.parse(readFileSync("source.json", "utf8"))
  : null;
function timing(stage, ms) {
  if (source) appendFileSync("metrics", JSON.stringify({ stage, ms }) + "\n");
}

const ads =
  source?.ads &&
  (!existsSync("rounds") ||
    !readFileSync("rounds", "utf8").includes("ad-showing"));
const input = readFileSync(0, "utf8");
const log = (line) => appendFileSync("rounds", line + "\n");
function task(name) {
  return {
    ownership: "agent",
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

function post(author, id, body) {
  return (
    '<article><a href="/' +
    author +
    "/status/" +
    id +
    '"><time>Today</time></a>' +
    '<div class="whitespace-pre-wrap" lang="en">' +
    body +
    "</div></article>"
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
  const count = 581;
  // Include the Markdown heading, paragraph separators and final newline.
  const rowChars = 63_266 - "# Transcript\n\n".length - 2 * (count - 1) - 1;
  return Array.from({ length: count }, (_, i) => {
    const seconds = Math.floor((i * duration) / count);
    const width = Math.floor(rowChars / count) + Number(i < rowChars % count);
    const text = (
      i === 0 && source?.exercise
        ? source.exercise
        : `Git lesson ${i + 1}. Create a branch, stage the changes, commit and inspect the history.`
    ).padEnd(width - "[00:00:00] ".length, ".");
    return segment(seconds, text);
  }).join("");
}

function installPlayer(window) {
  const video = window.document.querySelector("video");
  let time = 0;
  if (ads) {
    video.className = "ad-showing";
    video.play = async () => {};
  }
  video.pause = () => {};
  Object.defineProperties(video, {
    duration: { value: duration },
    readyState: { value: 4 },
    videoWidth: { value: 16 },
    videoHeight: { value: 9 },
    currentTime: {
      get: () => time,
      set(seconds) {
        time = seconds;
        log("seek " + seconds);
        if (video.className) log("ad seek");
      },
    },
    seeking: {
      get: () =>
        time === Number(process.env.STUCK_AT) ||
        source?.rows?.some(
          (row) => row.seconds === time && row.image === "stall",
        ),
    },
  });
  const canvas = window.HTMLCanvasElement.prototype;
  canvas.getContext = () => ({
    drawImage(source) {
      assert.equal(source, video);
    },
  });
  canvas.toDataURL = (type) => {
    assert.equal(type, "image/jpeg");
    const bytes = readFileSync(video.className ? "ad.jpg" : time + ".jpg");
    log("captured " + time);
    return "data:image/jpeg;base64," + bytes.toString("base64");
  };
}

let current;
let stalledSeek;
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
          .map(([author, text], i) => post(author, i + 1, text))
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
          ? '<meta itemprop="duration" content="PT1H8M30S"><video></video>' +
            transcript()
          : '<transcript-segment-view-model><div aria-hidden="true">0:01</div><span role="text">Example</span></transcript-segment-view-model>') +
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
      assert.match(
        url,
        /^https:\/\/docs\.example\.org\/(guide|branches|remotes)$/,
      );
      html = `<main>Navigation<article>Real documentation ${url} https://deeper.example.org/</article>Other text</main>`;
    }
    const { window } = new JSDOM("<main>" + html + "</main>", { url });
    if (window.document.querySelector("video")) installPlayer(window);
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
  evaluate: (fn, arg) => fn(arg),
  waitForFunction(fn, arg) {
    const video = document.querySelector("video");
    if (ads && arg?.type === "frame") {
      const start = performance.now();
      for (const ad of ["ad-showing", "ad-interrupting"]) {
        video.className = ad;
        log(ad);
        if (fn(arg)) break;
        video.className = "";
      }
      timing("adWait", performance.now() - start);
    }
    const start = performance.now();
    const ready = fn(arg);
    if (video && typeof arg === "number" && video.currentTime === arg)
      timing("seek", performance.now() - start);
    if (!ready) {
      // One stalled seek now spans several short readiness checks.
      if (video?.seeking && stalledSeek !== arg) {
        stalledSeek = arg;
        log("timeout " + arg);
      }
      throw Error("timeout");
    }
  },
};
navigationFixture(page);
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
