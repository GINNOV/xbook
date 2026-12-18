// Embedded before ego.mjs. Only the browser sends HTTP requests. Check every
// document hop before releasing it, then bind evidence to its network response.
const { BlockList, isIP } = await import("node:net");
const { default: dns } = await import("node:dns/promises");
const special = new BlockList();
for (const subnet of [
  "0.0.0.0/8",
  "10.0.0.0/8",
  "100.64.0.0/10",
  "127.0.0.0/8",
  "169.254.0.0/16",
  "172.16.0.0/12",
  "192.0.0.0/24",
  "192.0.2.0/24",
  "192.88.99.0/24",
  "192.168.0.0/16",
  "198.18.0.0/15",
  "198.51.100.0/24",
  "203.0.113.0/24",
  "224.0.0.0/3",
  "2001::/23",
  "2001:db8::/32",
  "2002::/16",
  "3fff::/20",
]) {
  const [ip, bits] = subnet.split("/");
  special.addSubnet(ip, +bits, ip.includes(":") ? "ipv6" : "ipv4");
}

function publicAddress(ip) {
  if (isIP(ip) === 4) return !special.check(ip);
  return (
    isIP(ip) === 6 &&
    /^[23][a-f0-9]{3}:/i.test(ip) &&
    !special.check(ip, "ipv6")
  );
}

function destination(raw) {
  const parsed = URL.parse(raw);
  if (
    !parsed ||
    !/^https?:$/.test(parsed.protocol) ||
    parsed.username ||
    parsed.password ||
    parsed.port ||
    !parsed.hostname.includes(".") ||
    isIP(parsed.hostname) ||
    parsed.hostname.includes(":") ||
    parsed.hostname
      .split(".")
      .some((part) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(part)) ||
    /(^|\.)(localhost|local|internal|lan|home|arpa|ts\.net|onion|invalid|test)$/.test(
      parsed.hostname,
    )
  )
    throw new Failure("unsafe_destination");
  parsed.hash = "";
  return parsed;
}

function checkIdentity(target, initial) {
  const { hostname, pathname, protocol, searchParams } = target;
  if (
    /^((accounts|consent)\.google\.com|consent\.youtube\.com)$/.test(
      hostname,
    ) ||
    /\/(login|log-in|signin|sign-in|consent|auth|challenge|captcha)(\/|$)/i.test(
      pathname,
    )
  )
    throw new Failure("access_required");
  if (initial.protocol === "https:" && protocol !== "https:")
    throw new Failure("unsafe_destination");
  let matches;
  switch (action.type) {
    case "frame":
    case "youtube":
      matches =
        /^(www\.)?youtube\.com$/.test(hostname) &&
        pathname === "/watch" &&
        searchParams.getAll("v").length === 1 &&
        searchParams.get("v") === action.id &&
        /^[\w-]{11}$/.test(action.id);
      break;
    case "x":
      matches =
        /^((www|mobile)\.)?x\.com$/.test(hostname) &&
        pathname.match(
          /^\/(?:\w+|i\/web)\/status(?:es)?\/(\d+)(?:\/(?:photo|video)\/\d+)?\/?$/,
        )?.[1] === action.id;
      break;
    case "resource":
      matches =
        hostname === initial.hostname &&
        target.search === initial.search &&
        pathname.replace(/\/$/, "") === initial.pathname.replace(/\/$/, "");
      break;
    case "image":
      // CDNs may change both host and path. Only a verified HTTP redirect
      // of the original request can establish that relationship.
      matches = true;
      break;
    default:
      throw new Failure("unsupported");
  }
  if (!matches) throw new Failure("wrong_source");
}

async function verifyHost(host) {
  const addresses = await dns.lookup(host, { all: true }).catch(() => []);
  if (
    !addresses.length ||
    !addresses.every(({ address }) => publicAddress(address))
  )
    throw new Failure("unsafe_destination");
}

function verifyResponse(response, expected) {
  if (
    destination(response.url).href !== expected ||
    !publicAddress(response.remoteIPAddress)
  )
    throw new Failure("unverified_navigation");
}

async function navigate() {
  const initial = destination(url);
  checkIdentity(initial, initial);
  const { frameTree } = await step("cdp", "Page.getFrameTree");
  const frame = frameTree.frame.id;
  await step("cdp", "Page.enable");
  await step("cdp", "Network.enable", {
    maxResourceBufferSize: 20000000,
    maxTotalBufferSize: 25000000,
  });
  await step("cdp", "Network.setCacheDisabled", { cacheDisabled: true });
  await step("cdp", "Fetch.enable", {
    patterns: [{ resourceType: "Document", requestStage: "Request" }],
  });
  if (
    action.type === "frame" &&
    !request.create &&
    (await step("url")) === url
  ) {
    await verifyHost(initial.hostname);
    return { href: initial.href, frame };
  }

  // goto holds Ego's page lock until load, preventing interception.
  await step("evaluate", (href) => location.replace(href), url);
  const deadline = Date.now() + 30000;
  let previous,
    redirect,
    response,
    loaded = false;
  while (Date.now() < deadline) {
    for (const { method, params } of await step("events")) {
      if (method === "Fetch.requestPaused") {
        const { requestId, networkId, request, redirectedRequestId, frameId } =
          params;
        try {
          if (
            frameId !== frame ||
            !networkId ||
            request.method !== "GET" ||
            response
          )
            throw new Failure("unverified_navigation");
          const target = destination(request.url);
          if (previous) {
            if (
              previous.requestId !== redirectedRequestId ||
              previous.networkId !== networkId ||
              !redirect ||
              ![301, 302, 303, 307, 308].includes(redirect.status)
            )
              throw new Failure("unverified_navigation");
            verifyResponse(redirect, previous.href);
            redirect = undefined;
          } else if (redirectedRequestId || target.href !== initial.href) {
            throw new Failure("unverified_navigation");
          }
          checkIdentity(target, initial);
          await verifyHost(target.hostname);
          previous = { requestId, networkId, href: target.href, frame };
        } catch (error) {
          await step("cdp", "Fetch.failRequest", {
            requestId,
            errorReason: "BlockedByClient",
          });
          if (frameId !== frame) continue;
          throw error;
        }
        await step("cdp", "Fetch.continueRequest", { requestId });
      }
      if (previous && params.requestId === previous.networkId) {
        if (method === "Network.requestWillBeSent")
          redirect = params.redirectResponse;
        if (method === "Network.loadingFailed")
          throw new Failure("unverified_navigation");
        if (method === "Network.responseReceived") {
          response = params.response;
          verifyResponse(response, previous.href);
          if (params.frameId !== frame || params.type !== "Document")
            throw new Failure("unverified_navigation");
          if ([401, 403, 407].includes(response.status))
            throw new Failure("access_required: denied");
          if (response.status === 429)
            throw new Failure("access_required: rate_limit");
          if (
            action.type === "resource" &&
            [502, 503, 504].includes(response.status)
          )
            throw new Failure("unavailable", "temporary");
          if (response.status !== 200) throw new Failure("unavailable");
        }
      }
      if (
        response &&
        method === "Page.frameStoppedLoading" &&
        params.frameId === frame
      )
        loaded = true;
    }
    if (loaded) return previous;
    await new Promise((resolve) => setTimeout(resolve, 40));
  }
  throw new Failure("unverified_navigation");
}
