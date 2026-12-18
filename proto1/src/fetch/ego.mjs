// Embedded by ego.rs. Only JSON inputs cross the Rust / Ego Lite boundary.
const fs = await import("node:fs/promises");
const { action, url, name, dir, id } = request;
let task, page, navigation;

// V1 has a strict {error, stopped} failure envelope. Keep a stable reason in
// error and use stopped for the controller's stop-vs-gap decision.
class Failure extends Error {
  constructor(reason, detail = "") {
    super(detail ? reason + ": " + detail : reason);
    this.reason = reason;
    this.stopped = ![
      "unsupported",
      "unavailable",
      "wrong_source",
      "no_primary",
      "invalid_media",
    ].includes(reason);
  }
}

async function assertOwned() {
  if (
    task.ownership !== "agent" ||
    !(await task.tabs()).some(
      (tab) => tab.label === "p1" && tab.openedBy === "agent",
    )
  )
    throw new Failure("ownership_lost");
}

async function inspectPage(final = false) {
  // A script or meta refresh may try to replace a loaded document while
  // extraction is in progress. Never release a second navigation.
  if (navigation.frame) {
    for (const { method, params } of await step("events")) {
      if (method !== "Fetch.requestPaused") continue;
      await step("cdp", "Fetch.failRequest", {
        requestId: params.requestId,
        errorReason: "BlockedByClient",
      });
      if (params.frameId === navigation.frame)
        throw new Failure("unverified_navigation");
    }
  }
  if (new URL(await page.url()).href.split("#")[0] !== navigation.href)
    throw new Failure("unverified_navigation");
  const observation = await page.evaluate(
    ({ href, video, final, observe }) => {
      const current = new URL(location.href);
      current.hash = "";
      if (current.href !== href) return "unverified_navigation";
      // Templates and closed dialogs can contain real login controls. Only
      // ignore a barrier when it is hidden, never just because prose exists.
      const visible = (el) => {
        for (let n = el; n; n = n.parentElement) {
          const style = document.defaultView.getComputedStyle(n);
          if (
            style.display === "none" ||
            style.contentVisibility === "hidden" ||
            style.opacity === "0" ||
            (n === el && ["hidden", "collapse"].includes(style.visibility))
          )
            return false;
        }
        return true;
      };
      const shown = (selector) => {
        const first = document.querySelector(selector);
        if (!first || visible(first)) return first;
        return [...document.querySelectorAll(selector)].find(visible);
      };
      const dialog = shown("[aria-modal=true], dialog[open]");
      const labels = [
        document.title,
        shown("h1, [role=heading]")?.innerText,
        dialog?.innerText,
      ].map((text) => text?.trim() || "");
      if (labels.some((s) => /^(access denied|forbidden)\b/i.test(s)))
        return "access_required: denied";
      if (
        shown('iframe[src*="captcha" i]') ||
        labels.some((s) =>
          /^(just a moment|verify (you|your)|captcha)\b/i.test(s),
        )
      )
        return "access_required: challenge";
      if (
        shown('form[action*="consent" i]') ||
        labels.some((s) =>
          /^(accept cookies|consent|before you continue)\b/i.test(s),
        )
      )
        return "access_required: consent";
      if (
        shown('input[type=password], form[action*="login" i]') ||
        labels.some((s) =>
          /^(please )?(sign in|log in|authentication required)\b/i.test(s),
        )
      )
        return "access_required: sign_in";
      if (dialog || shown("ytd-player-error-message-renderer"))
        return "access_required";
      if (
        /^(page not found|404|video unavailable|something went wrong)/i.test(
          document.title.trim(),
        )
      )
        return "unavailable";
      if (video) {
        const roots = document.querySelectorAll("ytd-watch-flexy");
        if (
          (final && roots.length !== 1) ||
          roots.length > 1 ||
          (roots.length &&
            (roots[0].getAttribute("video-id") !== video ||
              roots[0].closest("[hidden], [aria-hidden=true]")))
        )
          return "wrong_source";
      }
      if (observe) {
        const v = document.querySelector("ytd-watch-flexy video");
        const ad = document.querySelector(".ad-showing, .ad-interrupting");
        let state = "loading";
        if (ad) state = "ad";
        else if (v?.seeking) state = "seeking";
        else if (v && v.readyState < 2) state = "buffering";
        else if (v) state = v.paused ? "paused" : "playing";
        return {
          state,
          actual: !ad && Number.isFinite(v?.currentTime) ? v.currentTime : null,
        };
      }
      return null;
    },
    {
      observe: action.type === "frame",
      href: navigation.href,
      final,
      video: ["youtube", "frame"].includes(action.type) ? action.id : null,
    },
  );
  if (observation?.state) await emit("heartbeat", { player: observation });
  else if (observation) throw new Failure(observation);
}
let sequence = 0;
let command = 0;
let paused = false;
const cancelled = new Error("Cancelled");

async function emit(type, fields = {}) {
  const seq = ++sequence;
  const message = { id, seq, event: { type, ...fields } };
  const path = dir + "/event-" + seq + ".json";
  await fs.writeFile(path + ".tmp", JSON.stringify(message), {
    flag: "wx",
    mode: 0o600,
  });
  await fs.rename(path + ".tmp", path);
}

async function checkpoint() {
  do {
    const seq = command + 1;
    let input;
    try {
      input = await fs.readFile(dir + "/command-" + seq + ".json", "utf8");
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
      // A detached round must stop once its controller retires the attempt.
      await fs.access(dir);
    }
    if (input !== undefined) {
      const msg = JSON.parse(input);
      if (
        msg.seq !== seq ||
        msg.id?.version !== 1 ||
        msg.id.run !== id.run ||
        msg.id.operation !== id.operation ||
        msg.id.attempt !== id.attempt
      )
        throw Error("Invalid control identity or sequence");
      command = seq;
      if (msg.command === "stop") throw cancelled;
      if (msg.command !== "pause" || paused) throw Error("Invalid control");
      paused = true;
      await emit("paused", { command });
    }
    if (paused) {
      await new Promise((resolve) => setTimeout(resolve, 200));
      await emit("heartbeat");
    }
  } while (paused);
}

// Each browser call is indivisible. Split cooperative waits into short slices.
async function step(method, ...args) {
  await checkpoint();
  if (navigation && (method === "evaluate" || method === "waitForFunction")) {
    const checkOwnership =
      action.type === "frame" || action.type === "resource";
    if (checkOwnership) await assertOwned();
    await inspectPage();
    if (checkOwnership) await assertOwned();
    await checkpoint();
  }
  return page[method](...args);
}

async function until(condition, arg, timeout = 6000) {
  for (let remaining = timeout; remaining > 0; remaining -= 250) {
    await emit("heartbeat");
    try {
      await step("waitForFunction", condition, arg, {
        timeout: Math.min(remaining, 250),
      });
      return true;
    } catch (error) {
      if (!/timeout|timed out/i.test(error.message)) throw error;
    }
  }
  await checkpoint();
  return false;
}

async function youtube() {
  const ready = await until(
    (id) =>
      document.querySelector("ytd-watch-flexy")?.getAttribute("video-id") ===
        id &&
      document
        .querySelector("ytd-watch-flexy h1.ytd-watch-metadata")
        ?.innerText.trim(),
    action.id,
    12000,
  );
  if (!ready) throw new Failure("no_primary", "Missing watch page or title");
  await step("snapshot", { scope: "full_page" });
  await step("evaluate", () =>
    document
      .querySelector("ytd-watch-flexy #description-inline-expander #expand")
      ?.click(),
  );
  const video = await step("evaluate", () => {
    const meta = (key) =>
      document.querySelector('meta[itemprop="' + key + '"]')?.content;
    const count = (key) =>
      document
        .querySelector('meta[content$="/' + key + 'Action"]')
        ?.parentElement.querySelector("[itemprop=userInteractionCount]")
        ?.content;
    const duration = meta("duration")?.match(
      /^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?$/,
    );
    const desc = document.querySelector(
      "ytd-watch-flexy #description-inline-expander #attributed-description-text, ytd-watch-flexy #description-inline-expander yt-attributed-string, ytd-watch-flexy #description-inline-expander #description-text",
    );
    let description = desc?.innerText.trim() || "";
    for (const a of desc?.querySelectorAll("a[href]") || []) {
      const label = a.innerText.trim();
      const link = new URL(a.href);
      const full =
        link.pathname === "/redirect" ? link.searchParams.get("q") : a.href;
      if (
        label &&
        /^https?:\/\//.test(full) &&
        link.pathname !== "/watch" &&
        !label.startsWith("#")
      ) {
        description = description.replace(label, () => full);
      }
    }
    return {
      title: document
        .querySelector("ytd-watch-flexy h1.ytd-watch-metadata")
        .innerText.trim(),
      channel:
        document
          .querySelector("ytd-watch-flexy #owner #channel-name")
          ?.innerText.trim() || "",
      date: meta("uploadDate"),
      likes: count("Like"),
      views: count("Watch"),
      duration: duration
        ? (+duration[1] || 0) * 3600 +
          (+duration[2] || 0) * 60 +
          (+duration[3] || 0)
        : null,
      thumbnail: document.querySelector('meta[property="og:image"]')?.content,
      description,
      hidden_description: !!desc?.querySelector(
        "[hidden], [aria-hidden=true], details:not([open])",
      ),
    };
  });

  await step("snapshot", { scope: "full_page" });
  const opened = await step("evaluate", () => {
    const button = [
      ...document.querySelectorAll(
        "ytd-watch-flexy ytd-video-description-transcript-section-renderer button, ytd-watch-flexy button[aria-label='Show transcript']",
      ),
    ].find((b) => b.getClientRects().length);
    button?.click();
    return !!button;
  });
  if (opened)
    await until(
      () =>
        !!document.querySelector(
          "ytd-watch-flexy transcript-segment-view-model, ytd-watch-flexy ytd-transcript-segment-renderer",
        ),
    );
  Object.assign(
    video,
    await step("evaluate", () => {
      const rows = [
        ...document.querySelectorAll(
          "ytd-watch-flexy transcript-segment-view-model, ytd-watch-flexy ytd-transcript-segment-renderer",
        ),
      ];
      const transcript = [];
      const missing_intervals = [];
      for (const [index, row] of rows.entries()) {
        const time = row
          .querySelector(".segment-timestamp, [aria-hidden=true]")
          ?.textContent.trim();
        const text = row
          .querySelector(".segment-text, span[role=text]")
          ?.textContent.trim();
        const timed = /^(?:\d+:)?\d{1,2}:[0-5]\d$/.test(time);
        if (!text || !timed || row.closest("[hidden], [aria-hidden=true]")) {
          missing_intervals.push(timed ? time : "untimed row " + (index + 1));
        }
        if (text && !row.closest("[hidden], [aria-hidden=true]"))
          transcript.push(timed ? "[" + time + "] " + text : text);
      }
      return {
        transcript,
        missing_intervals,
        transcript_language:
          rows[0]?.querySelector("[lang]")?.lang || rows[0]?.lang || null,
      };
    }),
  );

  if (action.captionsOnly) return video.transcript;
  if (
    !video.transcript.length &&
    (
      video.description
        .replace(/https?:\/\/\S+/g, "")
        .match(/[\p{L}\p{N}]/gu) || []
    ).length < 12
  )
    throw new Failure(
      "no_primary",
      "No readable transcript or creator description",
    );
  video.comments = [];
  if (!action.limit) return video;
  // Only top-level threads in YouTube's default Top comments order. No replies or recommendations.
  for (let pass = 0; pass < 6; pass++) {
    const before = await step(
      "evaluate",
      (limit) => {
        const rows = document.querySelectorAll(
          "ytd-watch-flexy ytd-comments ytd-comment-thread-renderer",
        );
        if (rows.length < limit)
          (
            rows[rows.length - 1] ||
            document.querySelector("ytd-watch-flexy ytd-comments")
          )?.scrollIntoView({ block: "start", behavior: "instant" });
        return rows.length;
      },
      action.limit,
    );
    if (before >= action.limit) break;
    if (
      !(await until(
        (n) =>
          document.querySelectorAll(
            "ytd-watch-flexy ytd-comments ytd-comment-thread-renderer",
          ).length > n,
        before,
        3500,
      )) &&
      pass >= 2
    )
      break;
  }
  const status = await step("evaluate", () => {
    const panel = document.querySelector("ytd-watch-flexy ytd-comments");
    const message =
      panel?.querySelector("ytd-message-renderer")?.innerText.trim() || "";
    if (
      panel?.querySelector("[data-comments-disabled=true]") ||
      /comments are turned off|comments (?:are )?disabled|commenti sono disattivati/i.test(
        message,
      )
    )
      return "disabled";
    if (
      /^(?:no comments(?: yet)?|0 comments|nessun commento)[.!]?$/i.test(
        message,
      ) ||
      /^0 (comments|commenti)$/i.test(
        panel?.querySelector("#count")?.innerText.trim(),
      )
    )
      return "empty";
    return null;
  });
  if (status) return { ...video, comments_status: status };
  video.comments = await step(
    "evaluate",
    (limit) =>
      [
        ...document.querySelectorAll(
          "ytd-watch-flexy ytd-comments ytd-comment-thread-renderer",
        ),
      ]
        .slice(0, limit)
        .map((row) => {
          const body = row.querySelector("[id=content-text]");
          let text = body?.textContent.trim() || "";
          for (const a of body?.querySelectorAll("a[href]") || []) {
            const link = new URL(a.href);
            const full =
              link.pathname === "/redirect"
                ? link.searchParams.get("q")
                : a.href;
            if (
              a.textContent &&
              /^https?:\/\//.test(full) &&
              (link.hostname !== location.hostname ||
                link.pathname === "/redirect")
            ) {
              text = text.replace(a.textContent, () => full);
            }
          }
          return {
            author:
              row.querySelector("[id=author-text]")?.innerText.trim() ||
              "Unknown commenter",
            text,
            likes: row
              .querySelector("[id=vote-count-middle]")
              ?.innerText.trim(),
            pinned: !!row
              .querySelector("[id=pinned-comment-badge]")
              ?.innerText.trim(),
            url: row.querySelector("[id=published-time-text] a")?.href,
          };
        })
        .filter((row) => row.text),
    action.limit,
  );
  return video;
}

// Runs in the page. Inspect and act in one turn so a mid-roll cannot
// replace the content between the readiness check and drawImage.
function probeFrame({ id, duration, seconds, sought, allowAd }) {
  const root = document.querySelector("ytd-watch-flexy");
  const videos = document.querySelectorAll("ytd-watch-flexy video");
  if ((root && root.getAttribute("video-id") !== id) || videos.length > 1)
    return { status: "unavailable" };
  const v = videos[0];
  const player = v?.closest("#movie_player");
  const ad = document.querySelector(".ad-showing, .ad-interrupting");
  const offered = Symbol.for("xbook.skipOffer");
  if (ad) {
    if (allowAd && player?.contains(ad)) {
      const controls = player.querySelectorAll(
        ".ytp-ad-module button:is(.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern)",
      );
      const control = [...controls].find((button) => {
        if (
          button.closest(
            "a, [href], [role=link], form, [form], [formaction], [disabled], [aria-disabled=true], [hidden], [aria-hidden=true], [inert]",
          ) ||
          button.querySelector("a, [href], [role=link]") ||
          !button.matches(":enabled") ||
          !button.checkVisibility({
            opacityProperty: true,
            visibilityProperty: true,
          })
        )
          return false;
        const { x, y, width, height } = button.getBoundingClientRect();
        return (
          width > 0 &&
          height > 0 &&
          button.contains(
            document.elementFromPoint(x + width / 2, y + height / 2),
          )
        );
      });
      // One offer can stay visible across probes and even a retry.
      if (!control) delete player[offered];
      if (control && player[offered] !== control) {
        player[offered] = control;
        control.click();
      } else if (v.paused) {
        v.muted = true;
        v.play().catch(() => {});
      }
    }
    return { status: "ad" };
  }
  if (player) delete player[offered];
  if (!duration || v?.error) return { status: "unavailable" };
  if (!v || !v.readyState) return { status: "loading" };
  if (
    !Number.isFinite(v.duration) ||
    v.duration <= seconds ||
    Math.abs(v.duration - duration) >= 3
  )
    return { status: "unavailable" };
  if (!sought) {
    v.muted = true;
    v.pause();
    try {
      v.currentTime = seconds;
    } catch {
      return { status: "unavailable" };
    }
    return { status: "seeking" };
  }
  const actual = v.currentTime;
  const distance = Math.abs(actual - seconds);
  if (
    v.seeking ||
    v.readyState < 2 ||
    !v.videoWidth ||
    !v.videoHeight ||
    !Number.isFinite(actual) ||
    distance > 0.5
  ) {
    let buffered = 0;
    for (let i = 0; i < v.buffered.length; i++) {
      if (v.buffered.start(i) <= seconds)
        buffered = Math.max(buffered, v.buffered.end(i));
    }
    return { status: "buffering", buffered, distance, ready: v.readyState };
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.min(1600, v.videoWidth);
  canvas.height = (canvas.width * v.videoHeight) / v.videoWidth;
  try {
    canvas.getContext("2d").drawImage(v, 0, 0, canvas.width, canvas.height);
    return {
      status: "captured",
      actual,
      data: canvas.toDataURL("image/jpeg", 0.9).split(",")[1],
    };
  } catch {
    return { status: "unavailable" };
  }
}

async function frame() {
  const { id, seconds, duration, recoveryMs } = action;
  let sought = false;
  let adSince, waitingSince;
  let lastProgress = performance.now();
  let nearest = Infinity,
    buffered = 0,
    ready = 0;
  const spent = () =>
    waitingSince === undefined
      ? 0
      : Math.min(recoveryMs, Math.ceil(performance.now() - waitingSince));
  const result = (status, actual) => ({ status, actual, wait_ms: spent() });

  for (;;) {
    await emit("heartbeat");
    const probe = await step("evaluate", probeFrame, {
      id,
      seconds,
      duration,
      sought,
      allowAd: spent() < recoveryMs,
    });
    const now = performance.now();
    if (probe.status === "captured") {
      await checkpoint();
      await assertOwned();
      await fs.writeFile(action.path, Buffer.from(probe.data, "base64"), {
        flag: "wx",
        mode: 0o600,
      });
      return result("captured", probe.actual);
    }
    if (probe.status === "unavailable") return result("unavailable");
    if (probe.status === "ad") {
      adSince ??= now;
      sought = false;
      nearest = Infinity;
      ready = buffered = 0;
    } else {
      if (adSince !== undefined || probe.status === "seeking")
        lastProgress = now;
      adSince = undefined;
      if (probe.status === "seeking") {
        sought = true;
        continue;
      }
      if (
        probe.status === "buffering" &&
        (probe.distance < nearest ||
          probe.buffered > buffered ||
          probe.ready > ready)
      ) {
        nearest = Math.min(nearest, probe.distance);
        buffered = Math.max(buffered, probe.buffered);
        ready = Math.max(ready, probe.ready);
        lastProgress = now;
      }
    }
    waitingSince ??= now;
    const deadline =
      adSince === undefined ? lastProgress + 10000 : adSince + 45000;
    const wait = Math.min(250, deadline - now, recoveryMs - spent());
    if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
    if (performance.now() >= deadline)
      return result(adSince === undefined ? "stalled" : "ad_timeout");
    if (spent() >= recoveryMs) return result("exhausted");
  }
}

async function xPost() {
  const found = await until(
    (id) =>
      [...document.querySelectorAll("article a[href]")].some((a) =>
        a.pathname.endsWith("/status/" + id),
      ),
    action.id,
    10000,
  );
  if (!found) throw new Failure("no_primary", "Missing requested X status");
  const tweets = new Map();
  let boundary = "scroll limit reached";
  let exchanges = 0;
  for (let pass = 0; pass < 12; pass++) {
    await step("snapshot");
    const batch = await step("evaluate", () => {
      const main = document.querySelector("main");
      if (!main || document.querySelectorAll("main").length !== 1)
        return { rows: [] };
      const first = main.querySelector("article");
      const end = [
        ...main.querySelectorAll("h2, [role=heading], button, a, span"),
      ].find(
        (el) =>
          !el.closest("article") &&
          ((el.matches("h2, [role=heading]") &&
            first &&
            first.compareDocumentPosition(el) &
              Node.DOCUMENT_POSITION_FOLLOWING) ||
            /^(discover more|more posts|recommended( for you)?|for you|you might like|who to follow|see all the replies|scopri di più|mostra tutte le risposte)$/i.test(
              el.innerText?.trim(),
            )),
      );
      const rows = [];
      for (const art of main.querySelectorAll("article")) {
        if (
          art.parentElement.closest(
            "article, aside, nav, [hidden], [data-testid=placementTracking]",
          ) ||
          art.closest(
            "[hidden], [aria-hidden=true], [data-testid=sidebarColumn]",
          ) ||
          art.querySelector('[data-testid="placementTracking"]')
        )
          continue;
        if (
          end &&
          end.compareDocumentPosition(art) & Node.DOCUMENT_POSITION_FOLLOWING
        )
          break;

        const visible = (container, sel) =>
          [...container.querySelectorAll(sel)].filter(
            (n) =>
              n.closest("article") === container &&
              !n.closest("[hidden], [aria-hidden=true]"),
          );
        const own = (sel) => visible(art, sel);
        const identityLinks = (links) =>
          links.filter(
            (a) =>
              a.origin === location.origin &&
              /^\/\w+\/status\/\d+$/.test(a.pathname) &&
              !a.closest(
                '[data-testid="tweetText"], div[lang].whitespace-pre-wrap',
              ) &&
              (a.querySelector("time") ||
                a.getAttribute("aria-current") === "page"),
          );
        const links = own("a[href]");
        const identifiers = identityLinks(links);
        if (identifiers.length !== 1) continue;
        const [status] = identifiers;
        const [, handle, , id] = status.pathname.split("/");
        const author = links.find(
          (a) =>
            a.pathname === "/" + handle &&
            a.innerText.trim() &&
            !a.innerText.startsWith("@"),
        );
        const body = own(
          '[data-testid="tweetText"], div[lang].whitespace-pre-wrap',
        )[0];
        const article = own('[data-testid="twitterArticleReadView"]')[0];
        const external = [];
        for (const a of links) {
          if (!/^https?:/.test(a.protocol)) continue;
          if (
            /^(www\.)?(x|twitter)\.com$/.test(a.hostname) &&
            (!/^\/\w+\/status\/\d+$/.test(a.pathname) ||
              a.pathname.endsWith("/" + id))
          )
            continue;
          external.push(
            a.hostname === "t.co" && /^https?:\/\/\S+$/.test(a.title)
              ? a.title
              : a.href,
          );
        }
        const count = (re) => {
          const label = own("button[aria-label], [role=button][aria-label]")
            .map((el) => el.ariaLabel)
            .find((s) => re.test(s));
          const n = label?.match(/[\d,.]+/)?.[0];
          return n ? Number(n.replace(/[,.]/g, "")) : null;
        };
        const nested = art.querySelector("article");
        const quotedText = nested?.querySelector(
          '[data-testid="tweetText"], div[lang].whitespace-pre-wrap',
        );
        let quote = null;
        if (
          quotedText &&
          quotedText.closest("article") === nested &&
          !quotedText.closest("[hidden], [aria-hidden=true]")
        ) {
          const ids = identityLinks(visible(nested, "a[href]"));
          const [, handle, , id] =
            ids.length === 1 ? ids[0].pathname.split("/") : [];
          quote = { id, handle, text: quotedText.innerText.trim() };
        }
        rows.push({
          id,
          handle,
          author_name: author?.innerText.trim() || "",
          created_at:
            status.querySelector("time")?.dateTime || status.innerText.trim(),
          text: body?.innerText.trim() || "",
          language: body?.lang || null,
          hidden: !!art.querySelector(
            '[data-testid="tweet-text-show-more-link"], [data-testid="tweetText"] [hidden]',
          ),
          likes: count(/\b(likes?|mi piace)\b/i),
          retweets: count(/\b(reposts?|retweets?|repost)\b/i),
          replies: count(/\b(repl(y|ies)|rispost[ae])\b/i),
          paid_partnership: !!art.querySelector('a[href*="paid-partnerships"]'),
          article_title: article?.querySelector(
            '[data-testid="twitter-article-title"],h1',
          )?.innerText,
          article_body: article?.innerText,
          quote,
          external_urls: [...new Set(external)],
          photo_urls: own('img[src*="pbs.twimg.com/media/"]').map((i) => i.src),
          video_thumb_urls: own("video[poster]").map((v) => v.poster),
          alt: own('img[src*="pbs.twimg.com/media/"]')
            .map((i) => i.alt)
            .filter((t) => t && !/^(Image|Immagine)$/i.test(t)),
        });
      }
      return { rows, end: end ? "conversation boundary" : null };
    });
    if (!pass && batch.rows.filter((row) => row.id === action.id).length !== 1)
      throw new Failure(
        "wrong_source",
        "Requested post missing before recommendation boundary",
      );
    for (const row of batch.rows) {
      if (
        !/[\p{L}\p{N}\p{Extended_Pictographic}]/u.test(
          row.text + (row.article_body || ""),
        )
      ) {
        if (row.id === action.id)
          throw new Failure("no_primary", "No readable root post");
        continue;
      }
      if (action.single && row.id !== action.id) continue;
      const root = tweets.get(action.id);
      if (root && !tweets.has(row.id)) {
        const exchange =
          exchanges > 0 ||
          row.handle.toLowerCase() !== root.handle.toLowerCase();
        if (
          (exchange && exchanges >= action.limit) ||
          tweets.size >= action.limit + 40
        ) {
          boundary = "capture limit reached";
          break;
        }
        if (exchange) exchanges++;
      }
      tweets.set(row.id, row);
    }
    if (batch.end && boundary !== "capture limit reached") {
      boundary = batch.end;
      break;
    }
    if (action.single && tweets.has(action.id)) {
      boundary = "single post";
      break;
    }
    if (
      boundary === "capture limit reached" ||
      (action.limit > 0 && exchanges >= action.limit) ||
      tweets.size >= action.limit + 40
    ) {
      boundary = "capture limit reached";
      break;
    }
    await step("evaluate", () => window.scrollBy(0, innerHeight * 0.85));
    const changed = await until(
      (ids) =>
        [...document.querySelectorAll("article a[href]")].some((a) => {
          const id = a.pathname.match(/^\/\w+\/status\/(\d+)$/)?.[1];
          return id && !ids.includes(id);
        }),
      [...tweets.keys()],
      1800,
    );
    if (
      !changed &&
      (await step(
        "evaluate",
        () =>
          scrollY + innerHeight >= document.documentElement.scrollHeight - 4,
      ))
    ) {
      boundary = await step(
        "evaluate",
        () =>
          [...document.querySelectorAll("main h2")].find((n) =>
            /see all the replies/i.test(n.innerText),
          )?.innerText || "end of visible conversation",
      );
      break;
    }
  }
  if (!tweets.has(action.id)) throw new Failure("wrong_source");
  return {
    tweets: action.single
      ? [{ ...tweets.get(action.id), resolved_url: navigation.href }]
      : [...tweets.values()],
    boundary,
  };
}

async function resource() {
  const result = await step(
    "evaluate",
    () => {
      const github = /^(www\.)?github\.com$/.test(location.hostname);
      if (
        github &&
        !/^\/[^/]+\/[^/]+(?:\/blob\/.+\/(?:readme(?:\.[^/]+)?|[^/]+\.md))?\/?$/i.test(
          location.pathname,
        )
      )
        return null;
      const excluded =
        "nav, header, footer, aside, form, button, script, style, noscript, template, [hidden], [aria-hidden=true], [role=navigation], [role=menu], [role=banner], [role=contentinfo], [role=feed], [inert]";
      const visible = (el) => {
        if (el.closest(excluded)) return false;
        for (let n = el; n; n = n.parentElement) {
          const style = document.defaultView.getComputedStyle(n);
          if (
            style.display === "none" ||
            style.contentVisibility === "hidden" ||
            style.visibility === "hidden" ||
            style.opacity === "0"
          )
            return false;
        }
        return true;
      };
      const roots = (selector) =>
        [...document.querySelectorAll(selector)].filter(visible);
      let candidates = roots(
        github
          ? "#readme article, [data-testid=readme] article, article.markdown-body"
          : "article",
      );
      if (!github && !candidates.length)
        candidates = roots("main, [role=main]").filter((el) =>
          el.querySelector("p, pre, blockquote"),
        );
      if (!github && !candidates.length) candidates = roots("body > pre");
      if (candidates.length !== 1) return null;
      const article = candidates[0];
      const walker = document.createTreeWalker(
        article,
        document.defaultView.NodeFilter.SHOW_TEXT,
      );
      const parts = [];
      let prose = "";
      let hidden = false;
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const el = node.parentElement;
        const text = node.textContent.trim();
        if (!text) continue;
        if (
          !visible(el) ||
          (el.closest("details:not([open])") && !el.closest("summary"))
        ) {
          if (
            !el.closest(
              "nav, header, footer, aside, form, button, script, style, noscript, template",
            )
          )
            hidden = true;
          continue;
        }
        const heading = el.closest("h1, h2, h3, h4, h5, h6, [role=heading]");
        parts.push(heading ? "### " + text : text);
        const link = el.closest("a[href]");
        if (link && /^https?:/.test(link.href) && text !== link.href)
          parts.push(link.href);
        if (!el.closest("a, h1, h2, h3, h4, h5, h6, [role=heading], [role=link]"))
          prose += text;
      }
      if ((prose.match(/[\p{L}\p{N}]/gu) || []).length < 12) return null;
      const text = parts.join("\n");
      const images = [...article.querySelectorAll("img")]
        .filter(
          (i) =>
            visible(i) &&
            i.naturalWidth >= 300 &&
            i.naturalHeight >= 150 &&
            /^https?:/.test(i.currentSrc),
        )
        .slice(0, 2)
        .map((i) => ({
          url: i.currentSrc,
          caption:
            i.alt ||
            i.closest("figure")?.querySelector("figcaption")?.innerText ||
            "",
        }));
      return {
        title: document.title,
        url: location.href,
        content: text,
        hidden,
        language: article.closest("[lang]")?.lang || null,
        images,
      };
    },
  );
  if (!result)
    throw new Failure(
      "no_primary",
      "No unambiguous readable article or README",
    );
  return result;
}

async function image() {
  const valid = await step(
    "evaluate",
    () =>
      /^image\/(png|jpeg|gif|webp|bmp|tiff)$/i.test(document.contentType) &&
      document.images.length === 1 &&
      document.images[0].naturalWidth > 0 &&
      document.images[0].naturalHeight > 0,
  );
  if (!valid) throw new Failure("invalid_media");
  const { body, base64Encoded } = await step("cdp", "Network.getResponseBody", {
    requestId: navigation.networkId,
  });
  const data = base64Encoded && Buffer.from(body, "base64");
  if (!data?.length || data.length > 20000000)
    throw new Failure("invalid_media");
  await checkpoint();
  await fs.writeFile(action.path, data, { flag: "wx", mode: 0o600 });
  return data.length;
}

async function capture() {
  const adapter = { x: xPost, youtube, frame, image, resource };
  if (!Object.hasOwn(adapter, action.type)) throw new Failure("unsupported");
  navigation = await navigate();
  if (action.type === "youtube") {
    await step("evaluate", () => {
      const video = document.querySelector("ytd-watch-flexy video");
      if (video) {
        video.muted = true;
        if (!document.querySelector(".ad-showing")) video.pause();
      }
    });
  }
  return adapter[action.type]();
}

try {
  if (id.version !== 1) throw Error("Unsupported control version");
  await emit("running");
  await checkpoint();
  const openSpace = request.create ? createTaskSpace : ownedSpace;
  task = await openSpace(name);
  await checkpoint();
  await assertOwned();
  page = task.page("p1");
  const result = await capture();
  await checkpoint();
  await assertOwned();
  await inspectPage(true);
  if (action.type === "frame" || action.type === "resource")
    await assertOwned();
  await checkpoint();
  await emit("saved", { value: result });
  await checkpoint();
  await emit("completed");
} catch (error) {
  if (error === cancelled) {
    await emit("cancelled", { command });
  } else {
    let failure =
      error instanceof Failure
        ? error
        : new Failure(
            !page ||
              /ownership|user.control|closed|EGO_TASK_SPACE/i.test(
                error.message,
              )
              ? "ownership_lost"
              : "unverified_capture",
          );
    if (
      [
        "access_required",
        "access_required: sign_in",
        "access_required: consent",
        "access_required: challenge",
      ].includes(failure.reason)
    ) {
      try {
        await assertOwned();
        await task.handOff();
      } catch {
        failure = new Failure("ownership_lost");
      }
    }
    await emit("failed", { error: failure.message, stopped: failure.stopped });
  }
}
