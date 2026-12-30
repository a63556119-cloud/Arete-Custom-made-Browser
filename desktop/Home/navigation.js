"use strict";

// Normalize user input before it can reach a link, location or search provider.
// Local checks only. Never transmit rejected text to a search provider.
function sensitiveInput(text) {
  return /[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(text) ||
    /(?:^|\s)(?:authorization\s*:|bearer\s+\S{8,}|-----BEGIN (?:[A-Z]+ )*PRIVATE KEY-----)/i.test(text) ||
    /(?:^|[\s?&#])(?:password|passwd|api[_-]?key|access_token|refresh_token|client_secret|private_key)\s*[:=]\s*\S/i.test(text) ||
    /(?:^|\s)(?:gh[pousr]_|github_pat_|sk-(?:proj-)?)[a-z0-9_-]{16,}/i.test(text);
}

function siteURL(raw) {
  if (typeof raw !== "string") return "";
  const text = raw.trim();
  if (text.length > 8192 || sensitiveInput(text) || text.includes("\\")) return "";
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
  if (typeof raw !== "string") return "";
  const q = raw.trim();
  if (!q || q.length > 8192 || sensitiveInput(q)) return "";
  const address = siteURL(q);
  if (address) return address;
  // Do not forward malformed URLs, credentials or local paths as search terms.
  if (
    (/^[a-z][a-z\d+.-]*:(?!\s)/i.test(q) && !/^(?:site|filetype|inurl|intitle|before|after):/i.test(q)) ||
    /^(?:javascript|data|file|about|chrome|resource|mailto|https?|ftp):/i.test(q) ||
    /^(?:[\\/]|[.~]{1,2}[\\/])/.test(q) ||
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
  const pins = [];
  for (const pair of value) {
    if (!Array.isArray(pair)) continue;
    const [label, address] = pair;
    if (typeof label !== "string" || label.length > 36 || !label.trim() ||
        sensitiveInput(label) || typeof address !== "string" || address.length > 2048 ||
        !siteURL(address)) continue;
    pins.push([label.trim(), address.trim()]);
    if (pins.length === 32) break;
  }
  return pins;
}
if (typeof module !== "undefined")
  module.exports = { siteURL, destination, validPins };
