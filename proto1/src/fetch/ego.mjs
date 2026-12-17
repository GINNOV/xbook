// Embedded by ego.rs. Only JSON inputs cross the Rust / Ego Lite boundary.
const fs = await import("node:fs/promises");
const { action, url, name, dir, id } = request;
let task, page;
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
        id && document.querySelector("h1.ytd-watch-metadata")?.innerText.trim(),
    action.id,
    12000,
  );
  if (!ready)
    throw Error(
      "Video unavailable. Check the link or sign in to YouTube in Ego Lite.",
    );
  await step("snapshot", { scope: "full_page" });
  await step("evaluate", () =>
    document.querySelector("#description-inline-expander #expand")?.click(),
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
      "#description-inline-expander #attributed-description-text, #description-inline-expander yt-attributed-string, #description-inline-expander #description-text",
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
      title: document.querySelector("h1.ytd-watch-metadata").innerText.trim(),
      channel:
        document.querySelector("#owner #channel-name")?.innerText.trim() || "",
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
    };
  });

  await step("snapshot", { scope: "full_page" });
  const opened = await step("evaluate", () => {
    const button = [
      ...document.querySelectorAll(
        "ytd-video-description-transcript-section-renderer button, button[aria-label='Show transcript']",
      ),
    ].find((b) => b.getClientRects().length);
    button?.click();
    return !!button;
  });
  if (opened)
    await until(
      () =>
        !!document.querySelector(
          "transcript-segment-view-model, ytd-transcript-segment-renderer",
        ),
    );
  video.transcript = await step("evaluate", () =>
    [
      ...document.querySelectorAll(
        "transcript-segment-view-model, ytd-transcript-segment-renderer",
      ),
    ]
      .map((row) => [
        row
          .querySelector(".segment-timestamp, [aria-hidden=true]")
          ?.textContent.trim(),
        row.querySelector(".segment-text, span[role=text]")?.textContent.trim(),
      ])
      .filter(([time, text]) => time && text)
      .map(([time, text]) => "[" + time + "] " + text),
  );

  video.comments = [];
  if (!action.limit) return video;
  // Only top-level threads in YouTube's default Top comments order. No replies or recommendations.
  for (let pass = 0; pass < 6; pass++) {
    const before = await step(
      "evaluate",
      (limit) => {
        const rows = document.querySelectorAll(
          "ytd-comments ytd-comment-thread-renderer",
        );
        if (rows.length < limit)
          (
            rows[rows.length - 1] || document.querySelector("ytd-comments")
          )?.scrollIntoView({ block: "start", behavior: "instant" });
        return rows.length;
      },
      action.limit,
    );
    if (before >= action.limit) break;
    if (
      !(await until(
        (n) =>
          document.querySelectorAll("ytd-comments ytd-comment-thread-renderer")
            .length > n,
        before,
        3500,
      )) &&
      pass >= 2
    )
      break;
  }
  video.comments = await step(
    "evaluate",
    (limit) =>
      [...document.querySelectorAll("ytd-comments ytd-comment-thread-renderer")]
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

async function frame() {
  // A pre-roll can share the content's video element. Wait for the requested
  // recording and verify duration before and after the seek.
  await step("evaluate", () => {
    const v = document.querySelector("video");
    if (v && v.paused && document.querySelector(".ad-showing")) {
      v.muted = true;
      v.play().catch(() => {});
    }
  });
  const valid = await until(
    ({ id, seconds, duration }) => {
      const v = document.querySelector("video");
      return (
        document.querySelector("ytd-watch-flexy")?.getAttribute("video-id") ===
          id &&
        !document.querySelector(".ad-showing, .ad-interrupting") &&
        v?.readyState >= 2 &&
        Number.isFinite(v.duration) &&
        v.duration > seconds &&
        (!duration || Math.abs(v.duration - duration) < 3)
      );
    },
    action,
    45000,
  );
  if (!valid)
    throw Error("No seekable video frame available (ad, gated or live video).");
  await step(
    "evaluate",
    (seconds) => {
      const v = document.querySelector("video");
      v.pause();
      v.currentTime = seconds;
    },
    action.seconds,
  );
  if (
    !(await until((seconds) => {
      const v = document.querySelector("video");
      return (
        !v.seeking &&
        v.readyState >= 2 &&
        Math.abs(v.currentTime - seconds) < 0.5
      );
    }, action.seconds))
  )
    throw Error("Video seek timed out");
  const data = await step(
    "evaluate",
    ({ seconds, duration }) => {
      const v = document.querySelector("video");
      if (
        (duration && Math.abs(v.duration - duration) >= 3) ||
        document.querySelector(".ad-showing, .ad-interrupting") ||
        Math.abs(v.currentTime - seconds) >= 0.5
      )
        return null;
      const canvas = document.createElement("canvas");
      canvas.width = Math.min(1600, v.videoWidth);
      canvas.height = (canvas.width * v.videoHeight) / v.videoWidth;
      canvas.getContext("2d").drawImage(v, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/jpeg", 0.9).split(",")[1];
    },
    action,
  );
  if (!data) throw Error("No verified frame at requested timestamp");
  await checkpoint();
  await fs.writeFile(action.path, Buffer.from(data, "base64"));
  return true;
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
  if (!found)
    throw Error(
      "Requested X post unavailable. Check the URL and your X sign-in in Ego Lite.",
    );
  const tweets = new Map();
  let boundary = "scroll limit reached";
  for (let pass = 0; pass < 12; pass++) {
    await step("snapshot");
    const batch = await step("evaluate", () => {
      const main = document.querySelector("main") || document;
      const end = [
        ...main.querySelectorAll("h2, [role=heading], button, a, span"),
      ].find(
        (el) =>
          !el.closest("article") &&
          /^(discover more|more posts|see all the replies|scopri di più|mostra tutte le risposte)$/i.test(
            el.innerText?.trim(),
          ),
      );
      const rows = [];
      for (const art of main.querySelectorAll("article")) {
        if (
          art.parentElement.closest("article") ||
          art.querySelector('[data-testid="placementTracking"]')
        )
          continue;
        if (
          end &&
          end.compareDocumentPosition(art) & Node.DOCUMENT_POSITION_FOLLOWING
        )
          break;
        art.querySelector('[data-testid="tweet-text-show-more-link"]')?.click();
        const own = (sel) =>
          [...art.querySelectorAll(sel)].filter(
            (n) => n.closest("article") === art,
          );
        const links = own("a[href]");
        const statuses = links.filter(
          (a) =>
            a.hostname === location.hostname &&
            /^\/\w+\/status\/\d+$/.test(a.pathname) &&
            !a.closest(
              '[data-testid="tweetText"], div[lang].whitespace-pre-wrap',
            ),
        );
        const status =
          statuses.find(
            (a) =>
              a.querySelector("time") ||
              a.getAttribute("aria-current") === "page",
          ) || statuses.find((a) => a.innerText.trim());
        if (!status) continue;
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
        const article = art.querySelector(
          '[data-testid="twitterArticleReadView"]',
        );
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
        rows.push({
          id,
          handle,
          author_name: author?.innerText.trim() || "",
          created_at:
            status.querySelector("time")?.dateTime || status.innerText.trim(),
          text: body?.innerText.trim() || "",
          likes: count(/\b(likes?|mi piace)\b/i),
          retweets: count(/\b(reposts?|retweets?|repost)\b/i),
          replies: count(/\b(repl(y|ies)|rispost[ae])\b/i),
          paid_partnership: !!art.querySelector('a[href*="paid-partnerships"]'),
          article_title: article?.querySelector(
            '[data-testid="twitter-article-title"],h1',
          )?.innerText,
          article_body: article?.innerText,
          quote: art
            .querySelector("article")
            ?.querySelector(
              '[data-testid="tweetText"], div[lang].whitespace-pre-wrap',
            )?.innerText,
          external_urls: [...new Set(external)],
          photo_urls: own('img[src*="pbs.twimg.com/media/"]').map((i) => i.src),
          video_thumb_urls: own("video[poster]").map((v) => v.poster),
          alt: own('img[src*="pbs.twimg.com/media/"]')
            .map((i) => i.alt)
            .filter((t) => t && !/^(Image|Immagine)$/i.test(t)),
        });
      }
      return { rows, end: end?.innerText.trim() };
    });
    for (const row of batch.rows) tweets.set(row.id, row);
    if (batch.end) {
      boundary = batch.end;
      break;
    }
    if (action.single && tweets.has(action.id)) {
      boundary = "single post";
      break;
    }
    const root = tweets.get(action.id);
    const others = [...tweets.values()].filter(
      (t) => t.handle !== root?.handle,
    );
    if (
      root &&
      (others.length >= Math.max(1, action.limit) ||
        tweets.size >= action.limit + 40)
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
  if (!tweets.has(action.id))
    throw Error("X did not display the bookmarked post.");
  return { tweets: [...tweets.values()], boundary };
}

async function resource() {
  return step(
    "evaluate",
    (limit) => {
      if (
        document.querySelector('input[type="password"]') ||
        /^(Access denied|Just a moment|Sign in|Log in|Page not found|404)/i.test(
          document.title,
        )
      ) {
        throw Error("Page unavailable, restricted or requires sign-in");
      }
      const article =
        document.querySelector("#readme article, article.markdown-body") ||
        document.querySelector("main article, article") ||
        document.querySelector("main, [role=main], pre") ||
        document.body;
      const images = [...article.querySelectorAll("img")]
        .filter(
          (i) =>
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
      const text = article.innerText.trim();
      if (!text && !images.length) throw Error("No readable content");
      return {
        title: document.title,
        url: location.href,
        content:
          text.slice(0, limit) + (text.length > limit ? "\n[truncated]" : ""),
        images,
      };
    },
    action.chars,
  );
}

async function image() {
  const valid = await step(
    "evaluate",
    () =>
      document.contentType.startsWith("image/") &&
      document.images[0]?.naturalWidth > 0 &&
      document.images[0]?.naturalHeight > 0,
  );
  if (!valid) throw Error("Expected an image in Ego Lite");
  // Use the browser's own origin and cookies, including after a CDN redirect.
  const path = action.path + ".part";
  try {
    const response = await step("fetch", await step("url"), {
      saveAs: path,
      timeout: 15000,
    });
    const bytes = (await fs.stat(path)).size;
    if (!response.ok || !bytes || bytes > 20000000)
      throw Error("Image unavailable or over 20 MB");
    await checkpoint();
    await fs.rename(path, action.path);
    return bytes;
  } finally {
    await fs.rm(path, { force: true });
  }
}

async function capture() {
  if (action.type !== "frame" || (await step("url")) !== url) {
    await step("goto", url, { timeout: 30000 });
  }
  if (action.type === "youtube" || action.type === "frame") {
    await step("evaluate", () => {
      const video = document.querySelector("video");
      if (video) {
        video.muted = true;
        if (!document.querySelector(".ad-showing")) video.pause();
      }
    });
  }
  const current = new URL(await step("url"));
  if (
    /^\/(i\/flow\/login|login|signin)(\/|$)/.test(current.pathname) ||
    ["accounts.google.com", "consent.youtube.com"].includes(current.hostname)
  ) {
    await checkpoint();
    await task.handOff();
    return {
      error:
        "Sign-in or consent required in Ego Lite. Complete it there, then start a new capture.",
      stopped: true,
    };
  }
  switch (action.type) {
    case "x":
      return xPost();
    case "youtube":
      return youtube();
    case "frame":
      return frame();
    case "image":
      return image();
    case "resource":
      return resource();
    default:
      throw Error("Unknown capture type");
  }
}

try {
  if (id.version !== 1) throw Error("Unsupported control version");
  await emit("running");
  await checkpoint();
  const openSpace = request.create ? createTaskSpace : ownedSpace;
  task = await openSpace(name);
  await checkpoint();
  page = task.page("p1");
  const result = await capture();
  if (result?.error) {
    await emit("failed", result);
  } else {
    await checkpoint();
    await emit("saved", { value: result });
    await checkpoint();
    await emit("completed");
  }
} catch (error) {
  if (error === cancelled) {
    await emit("cancelled", { command });
  } else {
    const message = String(error.message).slice(0, 360);
    await emit("failed", {
      error: message,
      stopped:
        !page || /control|ownership|closed|EGO_TASK_SPACE/i.test(message),
    });
  }
}
