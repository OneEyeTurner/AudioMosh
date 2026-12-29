// Cloudflare's copy of the page must be checked with the server before a browser uses it again, or
// a new index.html can run with a script of an older deploy.
"use strict";

/** Whether a `cache-control` answer forbids reuse without revalidation. */
function revalidates(cacheControl) {
  const directives = String(cacheControl || "").toLowerCase().split(",").map((d) => d.trim());
  // No copy is kept at all.
  if (directives.includes("no-store")) return true;
  // Either of these has a copy used without asking first, whatever stands beside it.
  if (directives.includes("immutable") || directives.some((d) => d.startsWith("stale-while-revalidate"))) return false;
  if (directives.includes("no-cache")) return true;
  // A browser may go by either of two max-ages, so every one must be zero.
  const ages = directives.filter((d) => d.startsWith("max-age="));
  return directives.includes("must-revalidate") && ages.length > 0 && ages.every((d) => d === "max-age=0");
}

module.exports = { revalidates };
