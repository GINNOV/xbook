// Execute the embedded adapter in a disposable child. No browser or network.
import { appendFileSync, readFileSync } from "node:fs";
import { JSDOM } from "jsdom";
import { navigationFixture } from "./navigation-fixture.mjs";

const script = readFileSync(0, "utf8");
const request = JSON.parse(
  script.match(/^const request = (.*);/)?.[1] ?? "null",
);
const log = (event) => appendFileSync("actions", event + "\n");
const { gate, status, takeover, fault, late, exitFailure } = JSON.parse(
  process.env.PAGE,
);
const linked = request?.action.type === "resource";
const task = {
  ownership: "agent",
  tabs: () => [{ label: "p1", openedBy: "agent" }],
  page: () => page,
  finish: () => log("finish"),
  handOff: () => log("handoff"),
};
const page = {
  url: () => request.url,
  snapshot() {},
  waitForFunction(fn, arg) {
    if (!fn(arg)) throw Error("timeout");
  },
  render(url) {
    log(request.action.type);
    const html = linked
      ? `<main><article><pre>«Install the offline package»</pre></article>${gate ?? ""}</main>`
      : `<main><article><a href="/alice/status/1"><time>Today</time></a>
         <div data-testid="tweetText">«Source instructions» https://docs.example.org/gist?key=SECRET</div>
         </article><h2>Discover more</h2></main>`;
    const { window } = new JSDOM(html, { url });
    Object.defineProperty(window.HTMLElement.prototype, "innerText", {
      get() {
        return this.textContent;
      },
    });
    const { document, location, Node } = window;
    Object.assign(globalThis, { document, location, Node });
  },
  evaluate(fn, arg) {
    if (linked) {
      log(arg?.href ? "inspect" : "extract");
      if (fault) throw Error("raw error cookie=SECRET session=SECRET");
      if (takeover) task.ownership = "user";
      if (late && arg?.final)
        document.body.insertAdjacentHTML("beforeend", late);
    }
    return fn(arg);
  },
};
navigationFixture(page, linked ? { status } : {});
globalThis.useTaskSpace = globalThis.createTaskSpace = () => task;
await import(
  "data:text/javascript;base64," + Buffer.from(script).toString("base64")
);
if (linked && exitFailure) {
  console.error("raw error cookie=SECRET");
  process.exitCode = 1;
}
