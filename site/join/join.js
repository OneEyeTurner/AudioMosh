// The ticket rides in the link's fragment, which browsers never send to a server.
"use strict";

// MAX_TICKET_CHARS in crates/mosh-engine/src/ticket.rs: "mosh2" and at most 1019 base32 letters,
// in either case. ASCII only: lowercasing first would turn the Kelvin sign into a k.
var TICKET = /^[Mm][Oo][Ss][Hh]2[A-Za-z2-7]{60,1019}$/;
var OLD_ORIGIN = "https://oneeyeturner.github.io";
var PAGE = "https://audiomosh.party/join/";
var RELEASES = "https://github.com/OneEyeTurner/AudioMosh/releases/latest";
var DEV_RELEASES = "https://github.com/OneEyeTurner/AudioMosh/releases/tag/dev";

/** The ticket in a fragment, with or without its "#", lowercased, or null. */
function ticketFrom(hash) {
  if (typeof hash !== "string") return null;
  var t = hash.charAt(0) === "#" ? hash.slice(1) : hash;
  return TICKET.test(t) ? t.toLowerCase() : null;
}

/** The deep link that opens AudioMosh, or AudioMosh Dev, with `ticket`. */
function appLink(ticket, dev) {
  return (dev ? "audiomosh-dev" : "audiomosh") + "://join/" + ticket;
}

/** A query string without `signin`, for the address bar. */
function unmarked(search) {
  var rest = search.slice(1).split("&").filter(function (part) { return part.split("=")[0] !== "signin"; }).join("&");
  return rest && "?" + rest;
}

/** "windows", "macos", "linux" or null, from navigator.userAgentData.platform when the browser
 * has it, else from the user agent. Phones and tablets get null: AudioMosh is a desktop app. */
function osOf(platform, ua) {
  var p = String(platform || "").toLowerCase();
  if (p) return p === "windows" ? "windows" : p === "macos" ? "macos" : p === "linux" ? "linux" : null;
  var u = String(ua || "").toLowerCase();
  if (/iphone|ipad|ipod|android|cros/.test(u)) return null;
  if (u.indexOf("windows") >= 0) return "windows";
  if (u.indexOf("macintosh") >= 0 || u.indexOf("mac os x") >= 0) return "macos";
  if (u.indexOf("linux") >= 0) return "linux";
  return null;
}

function main() {
  // A meta CSP cannot forbid framing, so a framed copy does nothing and offers only downloads.
  if (window.top !== window.self) return;
  var query = new URLSearchParams(location.search);
  var dev = query.has("dev");
  // The old address's link says "?signin": its visitor came to sign in. The mark is in the query,
  // because an older copy of this page and the app's join box take nothing but a ticket after "#".
  var toSignIn = query.has("signin");
  var ticket = ticketFrom(location.hash);
  var lost = !ticket && location.hash.length > 1;
  if (location.hash || toSignIn) {
    // The token leaves the address bar. The browser may have recorded the link already. "signin"
    // leaves too, so a reload or a copied address is a plain link.
    try {
      history.replaceState(null, "", location.pathname + unmarked(location.search));
    } catch (e) {
      // A page opened from a file cannot rewrite its address. Nothing else depends on it.
    }
  }
  var list = document.getElementById("list");
  var links = list.querySelectorAll("a");
  for (var i = 0; i < links.length; i++) links[i].href = dev ? DEV_RELEASES : RELEASES;
  var os = osOf(navigator.userAgentData && navigator.userAgentData.platform, navigator.userAgent);
  var mine = os && list.querySelector('[data-os="' + os + '"]');
  if (mine) {
    list.insertBefore(mine, list.firstChild);
    mine.className = "mine";
  }
  if (lost) {
    // The link held something that is no invite, as a cut-off link does: say so first.
    var none = document.getElementById("none");
    none.className = "no-invite";
    none.parentNode.insertBefore(none, document.querySelector(".no-invite"));
  }
  if (!ticket) return;
  // signin.js, which runs after this script, reads it once.
  if (toSignIn) document.getElementById("invite").setAttribute("data-arrival", "sign-in");
  document.getElementById("open").href = appLink(ticket, dev);
  var listen = document.getElementById("listen");
  listen.addEventListener("click", function () {
    listen.disabled = true;
    import("./listen/listen.js")
      .then(function (listener) {
        return listener.open(ticket);
      })
      .catch(function () {
        document.getElementById("player").hidden = false;
        document.getElementById("status").textContent = "The listener could not load. Open the invite link again.";
      });
  });
  // Sign-in works only at audiomosh.party, so at the old address signin.js shows this link to the
  // same invite there. The ticket stays in the fragment, which no server sees, and "?signin" says
  // the visitor came to sign in.
  if (location.origin === OLD_ORIGIN) document.getElementById("moved").href = PAGE + (dev ? "?dev&signin" : "?signin") + "#" + ticket;
  var noInvite = document.querySelectorAll(".no-invite");
  for (var j = 0; j < noInvite.length; j++) noInvite[j].hidden = true;
  document.title = document.getElementById("title").textContent = "Join an AudioMosh room";
  document.getElementById("invite").hidden = false;
  document.getElementById("get").textContent = "No AudioMosh yet?";
}

if (typeof module === "object" && module.exports) {
  module.exports = { ticketFrom: ticketFrom, appLink: appLink, osOf: osOf };
} else {
  main();
}
