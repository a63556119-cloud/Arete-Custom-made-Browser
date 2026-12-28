"use strict";

// Normalize user input before it can reach a link, location or search provider.
function siteURL(raw) {
  if (typeof raw !== "string") return "";
  const text = raw.trim();
  if (
    !/^https?:\/\//i.test(text) &&
    !/^(?:[\w-]+\.)+[\w-]+(?::\d+)?(?:[/?#]|$)|^localhost(?::\d+)?(?:[/?#]|$)/i.test(
      text,
    )
  )
    return "";
  try {
    const u = new URL(/^https?:\/\//i.test(text) ? text : "https://" + text);
    if (["https:", "http:"].includes(u.protocol) && !u.username && !u.password)
      return u.href;
  } catch {
    /* Invalid addresses never become pinned links. */
  }
  return "";
}

function destination(raw, provider = "google") {
  const q = raw.trim();
  if (!q) return "";
  const address = siteURL(q);
  if (address) return address;
  // Do not forward malformed URLs, credentials or local paths as search terms.
  if (
    /^[a-z][a-z\d+.-]*:\/\//i.test(q) ||
    /^(?:javascript|data|file|about|chrome|resource):|^[a-z]:[\\/]|^\\\\/i.test(
      q,
    ) ||
    /^[^\s/]+:[^\s/]*@/.test(q)
  )
    return "";
  const endpoint = new URL(
    provider === "youtube" ? "https://www.youtube.com/results" :
    provider === "reddit" ? "https://www.reddit.com/search/" :
    provider === "bing" ? "https://www.bing.com/search" :
    "https://www.google.com/search"
  );
  endpoint.searchParams.set(provider === "youtube" ? "search_query" : "q", q);
  return endpoint.href;
}

function validPins(value, fallback) {
  if (!Array.isArray(value)) return fallback;
  return value
    .filter(
      (p) =>
        Array.isArray(p) &&
        typeof p[0] === "string" &&
        p[0].trim() &&
        p[0].length <= 36 &&
        siteURL(p[1]),
    )
    .slice(0, 32);
}
if (typeof module !== "undefined")
  module.exports = { siteURL, destination, validPins };
