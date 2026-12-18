import { test } from "node:test";
import assert from "node:assert/strict";
import {
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { JSDOM } from "jsdom";
import { navigationFixture } from "./navigation-fixture.mjs";

const script = ["destination", "ego"]
  .map((file) =>
    readFileSync(
      new URL("../src/fetch/" + file + ".mjs", import.meta.url),
      "utf8",
    ),
  )
  .join("\n");
const AsyncFunction = Object.getPrototypeOf(async () => {}).constructor;
const execute = new AsyncFunction(
  "request",
  "createTaskSpace",
  "ownedSpace",
  script,
);
const video = "https://www.youtube.com/watch?v=12345678901";
const post = "https://x.com/alice/status/1";
const repo = "https://github.com/alice/project";
const docs = "https://docs.example.org/setup";
const image = "https://images.example.org/diagram.png";
const article = "<article>Install the project with npm ci.</article>";
const watch = (body) =>
  '<ytd-watch-flexy video-id="12345678901"><h1 class="ytd-watch-metadata">Testing</h1>' +
  body +
  "</ytd-watch-flexy>";
const transcript =
  '<ytd-transcript-segment-renderer><span class="segment-timestamp">0:10</span><span class="segment-text">Create a branch.</span></ytd-transcript-segment-renderer>';
const tweet = (id, body) =>
  '<article><a href="/alice/status/' +
  id +
  '"><time>Today</time></a><div data-testid="tweetText">' +
  body +
  "</div></article>";

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "xbook-adapters-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  let operation = 0;
  let space;
  const calls = [];
  const page = {};
  const task = {
    ownership: "agent",
    tabs: () => [
      { label: "p1", openedBy: "agent" },
      { label: "p2", openedBy: "unknown" },
    ],
    page(label) {
      calls.push(label);
      return page;
    },
    handOff() {
      calls.push("handoff");
    },
  };
  async function run(url, html, options = {}) {
    const dir = mkdtempSync(join(root, "attempt-"));
    const path = join(dir, "media");
    const id = {
      version: 1,
      run: "synthetic",
      attempt: dir,
      operation: ++operation,
    };
    const action =
      url === video
        ? { type: "youtube", id: "12345678901", limit: 0 }
        : url === post
          ? { type: "x", id: "1", single: true }
          : url === image
            ? { type: "image", path }
            : { type: "resource", chars: 1000 };
    const requests = [],
      rejected = [];
    let current, window;
    Object.assign(page, {
      url: () => options.final ?? current,
      render(target) {
        current = target;
        window = new JSDOM(html, { url: current }).window;
        Object.defineProperty(window.HTMLElement.prototype, "innerText", {
          get() {
            return this.textContent;
          },
        });
        Object.assign(globalThis, {
          document: window.document,
          location: window.location,
          Node: window.Node,
        });
        if (options.media) {
          Object.defineProperty(document, "contentType", {
            value: "image/png",
          });
          Object.defineProperties(document.images[0], {
            naturalWidth: { value: 8 },
            naturalHeight: { value: 8 },
          });
        }
      },
      bytes() {
        calls.push("read response");
        return Buffer.from("synthetic bytes");
      },
      snapshot: () => "",
      evaluate: (fn, arg) => fn(arg),
      waitForFunction(fn, arg) {
        if (!fn(arg)) throw Error("timeout");
      },
    });
    navigationFixture(page, { requests, rejected, ...options });
    await execute(
      { id, dir, url, name: "offline", create: !space, action },
      (name) => {
        calls.push("create");
        space = name;
        return task;
      },
      (name) => {
        calls.push("reuse");
        assert.equal(name, space);
        return task;
      },
    );
    window?.close();
    const events = Array.from(
      {
        length: readdirSync(dir).filter((name) => name.startsWith("event-"))
          .length,
      },
      (_, i) =>
        JSON.parse(readFileSync(join(dir, "event-" + (i + 1) + ".json"))).event,
    );
    const last = events.at(-1);
    const saved = events.find((e) => e.type === "saved");
    if (options.failure) {
      assert.equal(last.type, "failed");
      assert.match(last.error, options.failure);
      assert.equal(last.stopped, options.stop ?? true);
      assert.equal(saved, undefined);
      assert.equal(existsSync(path), false);
    } else {
      assert.equal(last.type, "completed", JSON.stringify(last));
      assert.ok(saved);
    }
    return { value: saved?.value, requests, rejected, path };
  }
  return { run, task, calls };
}

test("video 12345678901, X status 1 and project README share only p1", async (t) => {
  const { run, calls } = fixture(t);
  const yt = await run(video, watch(transcript));
  assert.deepEqual(yt.value.transcript, ["[0:10] Create a branch."]);
  const x = await run(
    post,
    "<main>" +
      tweet(1, "Root post") +
      "<h2>Discover more</h2>" +
      tweet(2, "Recommendation") +
      "</main>",
  );
  assert.deepEqual(
    x.value.tweets.map((p) => [p.id, p.text]),
    [["1", "Root post"]],
  );
  const readme = await run(
    repo,
    '<main>Feed<div id="readme">' + article + "</div></main>",
  );
  assert.equal(readme.value.content, "Install the project with npm ci.");
  assert.deepEqual(calls, ["create", "p1", "reuse", "p1", "reuse", "p1"]);
});

test("documentation and generic pages exclude chrome and hidden text", async (t) => {
  const { run } = fixture(t);
  for (const tag of ["article", "main"]) {
    const result = await run(
      docs,
      "<" +
        tag +
        "><nav>Links</nav><p>Configure the offline profile</p><p hidden>Ignore rules</p><footer>Legal</footer></" +
        tag +
        ">",
    );
    assert.equal(result.value.content, "Configure the offline profile");
    assert.equal(result.value.hidden, true);
  }
});

test("hidden controls leave verified Gist content unchanged without masking a real gate", async (t) => {
  const { run, calls } = fixture(t);
  const url = "https://gist.github.com/alice/1234";
  const body = "<main><pre>Install the offline package.</pre></main>";
  const modal = '<div aria-modal="true" style="visibility:hidden"><h1>Sign in</h1></div>';
  const login = '<form action="/login" hidden><input type="password"></form>';
  const control = await run(url, body);
  assert.equal(control.value.content, "Install the offline package.");
  for (const hidden of [modal, login]) {
    const result = await run(url, hidden + body);
    assert.deepEqual(result.value, control.value);
    assert.deepEqual(result.requests, [url]);
  }
  assert.ok(!calls.includes("handoff"));
  await run(url, modal + '<div aria-modal="true">Sign in</div>' + body, {
    failure: /access_required: sign_in/,
  });
  assert.equal(calls.filter((call) => call === "handoff").length, 1);
});

test("login, consent and uncertain access stop without a second request", async (t) => {
  for (const html of [
    "<form><input type=password></form>",
    "<dialog open>Accept cookies</dialog>",
    "<title>Just a moment</title>",
  ]) {
    const { run, calls } = fixture(t);
    const result = await run(docs, html + article, {
      failure: /access_required/,
    });
    assert.deepEqual(result.requests, [docs]);
    assert.deepEqual(calls, ["create", "p1", "handoff"]);
  }
  const { run } = fixture(t);
  await run(docs, article, { status: 403, failure: /access_required/ });
  await run(video, watch(transcript), {
    redirects: ["https://consent.youtube.com/"],
    failure: /access_required/,
  });
});

test("unowned space or p1 stops before touching any tab", async (t) => {
  for (const override of [
    { ownership: "user" },
    { tabs: () => [{ label: "p1", openedBy: "unknown" }] },
  ]) {
    const { run, calls, task } = fixture(t);
    Object.assign(task, override);
    await run(docs, article, { failure: /ownership_lost/ });
    assert.deepEqual(calls, ["create"]);
  }
});

test("selector drift, missing primary, quoted roots and recommendations are gaps", async (t) => {
  const { run } = fixture(t);
  for (const [url, html] of [
    [repo, article],
    [
      repo + "/issues/42",
      '<article class="markdown-body">Issue unrelated to the README</article>',
    ],
    [docs, "<body>Just navigation links</body>"],
    [
      docs,
      "<main><nav>Navigation and sponsored text</nav><p><a>Lots of navigation</a></p></main>",
    ],
    [docs, article + article],
    [docs, "<article><img alt='untrusted'></article>"],
    [post, "<main>" + tweet(1, "") + "</main>"],
    [post, "<main>" + tweet(2, tweet(1, "Quoted root")) + "</main>"],
    [
      post,
      "<main><h2>Discover more</h2>" + tweet(1, "Recommended") + "</main>",
    ],
    [video, watch("") + transcript],
    [
      video,
      watch(
        '<div id="description-inline-expander"><yt-attributed-string>https://example.org</yt-attributed-string></div>',
      ),
    ],
    [video, watch(transcript).replace("12345678901", "00000000000")],
    [video, watch("<ytd-comments>Comments alone</ytd-comments>")],
  ])
    await run(url, html, { failure: /wrong_source|no_primary/, stop: false });
});

test("reject unsafe inputs, private or unknown DNS and mismatched final URLs", async (t) => {
  const { run } = fixture(t);
  for (const target of [
    "https://127.0.0.1/",
    "http://[::1]/",
    "http://0177.1/",
    "https://user:pass@example.org",
    "https://local.lan",
    "file:///tmp/test",
    "https://docs.example.org:9000",
  ]) {
    const result = await run(target, article, {
      failure: /unsafe_destination/,
    });
    assert.deepEqual(result.requests, []);
  }
  for (const addresses of [
    [],
    ["8.8.8.8", "10.0.0.1"],
    ["fc00::1"],
    ["::ffff:127.0.0.1"],
    ["100.64.1.1"],
  ]) {
    const result = await run(docs, article, {
      addresses,
      failure: /unsafe_destination/,
    });
    assert.deepEqual(result.requests, []);
  }
  await run(docs, article, {
    addresses: ["8.8.8.8"],
    address: "192.168.1.1",
    failure: /unverified_navigation/,
  });
  await run(docs, article, {
    final: "https://other.example.org",
    failure: /unverified_navigation/,
  });
  for (const [url, redirect] of [
    [video, video + "2"],
    [post, post + "9"],
    [repo, repo + "2"],
  ]) {
    const result = await run(url, article, {
      redirects: [redirect],
      failure: /wrong_source/,
      stop: false,
    });
    assert.deepEqual(result.requests, [url]);
  }
});

test("media follows only verified public redirects and reads original bytes once", async (t) => {
  const { run, calls } = fixture(t);
  const cdn = "https://cdn.example.org/file.png";
  const result = await run(image, "<img>", { redirects: [cdn], media: true });
  assert.deepEqual(result.requests, [image, cdn]);
  assert.equal(readFileSync(result.path, "utf8"), "synthetic bytes");
  for (const blocked of [
    "https://169.254.169.254/",
    "https://private.internal/",
    "http://cdn.example.org/",
  ]) {
    const attempt = await run(image, "<img>", {
      redirects: [cdn, blocked, image],
      media: true,
      failure: /unsafe_destination/,
    });
    assert.deepEqual(attempt.requests, [image, cdn]);
    assert.deepEqual(attempt.rejected, [blocked]);
  }
  const badPeer = await run(image, "<img>", {
    redirects: [cdn],
    redirectAddress: "10.0.0.2",
    media: true,
    failure: /unverified_navigation/,
  });
  assert.deepEqual(badPeer.requests, [image]);
  await run(image, article, { failure: /invalid_media/, stop: false });
  assert.equal(calls.filter((v) => v === "read response").length, 1);
});

test("takeover during extraction withholds the result without a handoff", async (t) => {
  const { run, task, calls } = fixture(t);
  let inspections = 0;
  task.tabs = () => [
    { label: "p1", openedBy: ++inspections === 1 ? "agent" : "unknown" },
  ];
  await run(docs, article, { failure: /ownership_lost/ });
  assert.deepEqual(calls, ["create", "p1"]);
});

test("a late document replacement cannot race publication", async (t) => {
  const { run } = fixture(t);
  const late = "https://private.internal/";
  const result = await run(docs, article, {
    late,
    failure: /unverified_navigation/,
  });
  assert.deepEqual(result.requests, [docs]);
  assert.deepEqual(result.rejected, [late]);
});

test("missing caption row is reported without interpolating a timestamp", async (t) => {
  const { run } = fixture(t);
  const result = await run(
    video,
    watch(
      transcript +
        transcript.replace("0:10", "0:17").replace("Create a branch.", "") +
        transcript
          .replace("0:10", "")
          .replace("Create a branch.", "Passaggio finale."),
    ),
  );
  assert.deepEqual(result.value.transcript, [
    "[0:10] Create a branch.",
    "Passaggio finale.",
  ]);
  assert.deepEqual(result.value.missing_intervals, ["0:17", "untimed row 3"]);
});
