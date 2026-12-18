// Run only in the disposable browser child. Advance the module's monotonic
// clock by the requested delay, never by wall time spent in the test runner.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

export function installPlayer(window, action, source, log, timing) {
  const { document } = window;
  const player = document.querySelector("#movie_player");
  const video = player.querySelector("video");
  const mode = process.env.PLAYER;
  const target = action.seconds;
  const previous = readFileSync("rounds", "utf8");
  const retry = previous.includes("timeout " + target + "\n");
  const ads = source?.ads && !previous.includes("ad-showing");
  const stuck =
    target === Number(process.env.STUCK_AT) ||
    source?.rows?.some(
      (row) => row.seconds === target && row.image === "stall",
    ) ||
    (mode === "takeover" && !retry);
  let time = 0,
    ms = 0,
    paused = true,
    midroll = false;
  function showAd(name) {
    player.className = name;
    if (name) log(name);
    paused = true;
  }
  function offer(number) {
    const module = player.querySelector(".ytp-ad-module");
    module.innerHTML =
      '<a href="/advertiser" class="ytp-skip-ad-button">Skip</a>' +
      '<button class="ytp-skip-ad-button">Skip ad</button>';
    const button = module.querySelector("button");
    button.checkVisibility = () => !button.hidden;
    button.getBoundingClientRect = () => ({
      x: 0,
      y: 0,
      width: 50,
      height: 20,
    });
    document.elementFromPoint = () => button;
    module.onclick = (event) => {
      event.preventDefault();
      log(
        event.target === button ? "skip " + number + " at " + ms : "advertiser",
      );
    };
    return button;
  }
  let button;
  if (action.type === "frame") {
    if (ads || mode === "ads" || (mode === "long-ad" && target !== 681))
      showAd("ad-showing");
    if (mode === "ads") {
      button = offer(1);
      button.hidden = true;
    }
    globalThis.frameClock = {
      started: false,
      now: () => ms,
      sleep(resolve, delay) {
        if (!this.started) return resolve();
        assert.ok(delay > 0 && delay <= 500);
        ms += delay;
        if (stuck && ms === 10000) log("timeout " + time);
        if (ads && ms === 250) showAd("ad-interrupting");
        if (ads && ms === 500) showAd("");
        if (mode === "ads") {
          if (ms === 250) {
            button.hidden = false;
            button.disabled = true;
          }
          if (ms === 500) button.disabled = false;
          if (ms === 1000) {
            showAd("ad-interrupting");
            offer(2);
          }
          if (ms === 1500 || ms === 2000) showAd("");
        }
        if (mode === "long-ad" && ms === 45000) log("ad limit");
        resolve();
      },
    };
  }
  video.pause = () => {
    paused = true;
  };
  video.play = async () => {
    paused = false;
    if (mode === "ads") log("play");
  };
  Object.defineProperties(video, {
    duration: { get: () => (mode === "duration" && time ? 20 : 4110) },
    readyState: {
      get: () => (mode === "buffer" && time && ms < 15000 ? 1 : 4),
    },
    buffered: {
      value: {
        length: 1,
        start: () => 0,
        end: () => (mode === "buffer" ? ms / 1000 : 0),
      },
    },
    videoWidth: { value: 16 },
    videoHeight: { value: 9 },
    paused: { get: () => paused },
    currentTime: {
      get: () => (mode === "stale" ? time + 0.6 : time + (source?.offset ?? 0)),
      set(seconds) {
        time = seconds;
        log("seek " + seconds);
        if (player.className) log("ad seek");
        if (mode === "identity")
          player.parentElement.setAttribute("video-id", "99999999999");
        if (mode === "gate")
          player.insertAdjacentHTML("beforeend", '<input type="password">');
        if (mode === "ads" && !midroll) {
          midroll = true;
          showAd("ad-showing");
          offer(3);
        }
        if (mode === "takeover" && retry) {
          log("takeover");
          globalThis.lostOwnership = true;
        }
      },
    },
    seeking: { get: () => stuck },
  });
  const canvas = window.HTMLCanvasElement.prototype;
  canvas.getContext = () => ({
    drawImage(source) {
      assert.equal(source, video);
      assert.ok(video.readyState >= 2 && !video.seeking && !player.className);
    },
  });
  canvas.toDataURL = (type) => {
    assert.equal(type, "image/jpeg");
    const bytes = readFileSync(player.className ? "ad.jpg" : time + ".jpg");
    log("captured " + time);
    return "data:image/jpeg;base64," + bytes.toString("base64");
  };
  return (fn, arg) => {
    const start = performance.now();
    if (arg?.seconds !== undefined) globalThis.frameClock.started = true;
    const result = fn(arg);
    if (arg?.seconds !== undefined)
      timing(
        result.status === "ad" ? "adWait" : "seek",
        performance.now() - start,
      );
    return result;
  };
}
