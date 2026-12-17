// Simulate the Ego page lock and CDP request chain. No network or browser.
// Inject only in test processes, before evaluating the embedded module.
import dns from "node:dns/promises";
import assert from "node:assert/strict";

export function navigationFixture(page, options = {}) {
  const {
    redirects = [],
    requests = [],
    rejected = [],
    address = "8.8.8.8",
    status = 200,
  } = options;
  dns.lookup = async () =>
    (options.addresses ?? [address]).map((address) => ({ address }));
  const queue = [];
  const frameId = "main";
  const networkId = "network";
  const evaluate = page.evaluate;
  let hops;
  let index = 0;
  function pause() {
    queue.push({
      method: "Fetch.requestPaused",
      params: {
        frameId,
        networkId,
        requestId: String(index),
        redirectedRequestId: index ? String(index - 1) : undefined,
        request: { method: "GET", url: hops[index] },
      },
    });
  }
  page.evaluate = (fn, arg) => {
    if (!hops && typeof arg === "string") {
      hops = [arg, ...redirects];
      pause();
      return;
    }
    if (options.late && !arg?.href && !queue.length) {
      hops[index] = options.late;
      pause();
    }
    return evaluate(fn, arg);
  };
  page.events = () => queue.splice(0);
  page.cdp = async (method, args) => {
    switch (method) {
      case "Page.getFrameTree":
        return { frameTree: { frame: { id: frameId } } };
      case "Page.enable":
      case "Network.enable":
      case "Network.setCacheDisabled":
        return;
      case "Fetch.enable":
        assert.deepEqual(args.patterns, [
          { resourceType: "Document", requestStage: "Request" },
        ]);
        return;
      case "Fetch.failRequest":
        rejected.push(hops[index]);
        return;
      case "Fetch.continueRequest": {
        const url = hops[index];
        requests.push(url);
        if (++index < hops.length) {
          queue.push({
            method: "Network.requestWillBeSent",
            params: {
              requestId: networkId,
              redirectResponse: {
                url,
                status: 302,
                remoteIPAddress: options.redirectAddress ?? address,
              },
            },
          });
          return pause();
        }
        await page.render(url);
        queue.push(
          {
            method: "Network.responseReceived",
            params: {
              type: "Document",
              frameId,
              requestId: networkId,
              response: { url, status, remoteIPAddress: address },
            },
          },
          { method: "Page.frameStoppedLoading", params: { frameId } },
        );
        return;
      }
      case "Network.getResponseBody":
        assert.equal(args.requestId, networkId);
        return { base64Encoded: true, body: page.bytes().toString("base64") };
      default:
        assert.fail(method);
    }
  };
}
