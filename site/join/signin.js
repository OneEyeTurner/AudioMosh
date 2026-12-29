// "Sign in with Discord" on the invite page, so that the host's Discord friend walks in
// (docs/design/discord-friends.md, Sign in on the invite page). Discord's page opens in a window
// of its own and discord/callback.js sends the answer back here. The page keeps the pass the
// service signs for its key, with the Discord name and picture. It never keeps the token.
//
// listen.js reads window.moshPage for the page's key and pass, and for the sign-in. account() is
// null where it is not offered, else { name, busy }: name is null when signed out, and busy is null
// unless a sign-in is under way, then { kind: "waiting" | "finishing", line }. signIn() opens
// Discord, inside a click, and cancel() forgets a waiting one. onChange is called whenever the row
// changes.
(function () {
  "use strict";

  var ORIGIN = "https://audiomosh.party";
  var OLD_ORIGIN = "https://oneeyeturner.github.io";
  // On since Discord lists the redirect address and the pass service answers this page
  // (docs/discord.md, Developer Portal step). Off, the page offers no sign-in, except on this
  // machine, as the tests serve it.
  var LIVE = true;
  var LOCAL = ["localhost", "127.0.0.1"];
  var CLIENT_ID = "1579251998383939636";
  var AUTHORIZE_URL = "https://discord.com/oauth2/authorize";
  var TOKEN_URL = "https://discord.com/api/v10/oauth2/token";
  var PROFILE_URL = "https://discord.com/api/v10/users/@me";
  var PASS_URL = "https://api.audiomosh.party/v1/pass";
  var IDENTITY = "audiomosh.web.identity";
  var SIGN_IN = "audiomosh.web.discord";
  var CHANNEL = "audiomosh.discord";
  var TIMEOUT_MS = 10000;
  var DAY_MS = 24 * 60 * 60 * 1000;
  // PASS_LIFETIME_MS and CLOCK_SKEW_MS in crates/mosh-core/src/pass.rs.
  var MAX_AHEAD_MS = 7 * DAY_MS + 5 * 60 * 1000;
  // "audiomosh-pass-v1" and version 1, and the 142 bytes of a pass, in hex.
  var PASS_PREFIX = "617564696f6d6f73682d706173732d763101";
  var PASS = /^[0-9a-f]{284}$/;
  var CODE = /^[A-Za-z0-9._~-]{1,512}$/;
  var ERROR = /^[a-z_]{1,64}$/;
  var TOKEN = /^[\x21-\x7e]{1,512}$/;
  var SNOWFLAKE = /^[1-9][0-9]{0,19}$/;
  var AVATAR = /^(a_)?[0-9a-f]{32}$/;
  var NAME_CHARS = 64;
  // PKCS #8 for an Ed25519 private key is this header and then the 32-byte seed (RFC 8410).
  var PKCS8_HEADER = "302e020100300506032b657004220420";

  var BLOCKED = "Your browser blocked the sign-in window. Allow pop-ups for this page, then try again.";
  var CANCELLED = "Discord sign-in was cancelled.";
  var CLOCK = "Set this computer's clock, then sign in again.";
  var UNREACHABLE = "AudioMosh's sign-in service could not be reached. Try again in a minute.";
  var NOT_KEPT = "This browser would not keep the sign-in. Allow this site to store data, then try again.";
  var FAILED = "Discord sign-in did not work. Try again.";

  // The one line about a sign-in under way, for the row and for the listener's waiting screen.
  var UNDER_WAY = { waiting: "Waiting for Discord in the other window\u2026", finishing: "Signing in\u2026" };

  /** A sign-in under way in `state`, else null. */
  function busyOf(state) {
    var line = UNDER_WAY[state.kind];
    return line ? { kind: state.kind, line: line } : null;
  }

  function toHex(bytes) {
    return Array.from(bytes, function (b) { return b.toString(16).padStart(2, "0"); }).join("");
  }

  function fromHex(hex) {
    return Uint8Array.from(hex.match(/../g) || [], function (h) { return parseInt(h, 16); });
  }

  function base64url(bytes) {
    return btoa(String.fromCharCode.apply(null, bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function fromBase64url(text) {
    return Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), function (c) { return c.charCodeAt(0); });
  }

  /** 32 random bytes in base64url: the OAuth state, and the PKCE verifier. */
  function secret() {
    return base64url(crypto.getRandomValues(new Uint8Array(32)));
  }

  async function challengeOf(verifier) {
    var digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
    return base64url(new Uint8Array(digest));
  }

  /** Where Discord sends its answer, or null where the page offers no sign-in. */
  function redirectFor(origin, hostname, live) {
    var offered = LOCAL.indexOf(hostname) >= 0 || (live && origin === ORIGIN);
    return offered ? origin + "/join/discord/" : null;
  }

  function authorizeUrl(redirect, state, challenge) {
    var query = new URLSearchParams({
      response_type: "code",
      client_id: CLIENT_ID,
      redirect_uri: redirect,
      scope: "identify",
      state: state,
      code_challenge: challenge,
      code_challenge_method: "S256",
    });
    return AUTHORIZE_URL + "?" + query;
  }

  function isObject(value) {
    return typeof value === "object" && value !== null && Object.getPrototypeOf(value) === Object.prototype;
  }

  /** What the callback page sent, if it answers the sign-in that made `state`. */
  function answerFrom(data, state) {
    if (!isObject(data) || typeof data.state !== "string" || data.state !== state) return null;
    if (typeof data.error === "string") return ERROR.test(data.error) ? { error: data.error } : null;
    return typeof data.code === "string" && CODE.test(data.code) ? { code: data.code } : null;
  }

  function tokenFrom(body) {
    if (!isObject(body) || body.token_type !== "Bearer") return null;
    if (typeof body.scope !== "string" || body.scope.split(" ").indexOf("identify") < 0) return null;
    return typeof body.access_token === "string" && TOKEN.test(body.access_token) ? body.access_token : null;
  }

  function cut(name) {
    return Array.from(name).slice(0, NAME_CHARS).join("");
  }

  function profileFrom(body) {
    if (!isObject(body) || typeof body.id !== "string" || !SNOWFLAKE.test(body.id)) return null;
    var name = typeof body.global_name === "string" && body.global_name ? body.global_name : body.username;
    if (typeof name !== "string" || !name) return null;
    var hash = typeof body.avatar === "string" && AVATAR.test(body.avatar) ? body.avatar : null;
    return { name: cut(name), avatar: hash === null ? null : { id: body.id, hash: hash } };
  }

  /** `expiresAtMs` is ahead of `now`, and no further than a pass lasts. */
  function inDate(expiresAtMs, now) {
    return Number.isSafeInteger(expiresAtMs) && expiresAtMs > now && expiresAtMs <= now + MAX_AHEAD_MS;
  }

  function isPass(pass) {
    return typeof pass === "string" && PASS.test(pass) && pass.startsWith(PASS_PREFIX);
  }

  /** The service's answer to a request for `deviceKey`, which is 64 hex characters. */
  function passFrom(body, now, deviceKey) {
    if (!isObject(body) || !isPass(body.pass) || !inDate(body.expires_at_ms, now)) return null;
    // Bytes 30 to 62 of a pass are the device it is for.
    if (body.pass.slice(60, 124) !== deviceKey) return null;
    return { pass: body.pass, expiresAtMs: body.expires_at_ms };
  }

  /** mosh_core::pass::request_message: what the page key signs to ask for a pass. */
  function requestMessage(deviceKey, timestampMs) {
    var out = new Uint8Array(65);
    out.set(new TextEncoder().encode("audiomosh-pass-request-v1"), 0);
    out.set(deviceKey, 25);
    new DataView(out.buffer).setBigUint64(57, BigInt(timestampMs));
    return out;
  }

  /** The body of `POST /v1/pass`, signed with the page key's 32-byte `seed`. */
  async function passRequest(token, seed, timestampMs) {
    var pkcs8 = fromHex(PKCS8_HEADER + toHex(seed));
    var key = await crypto.subtle.importKey("pkcs8", pkcs8, "Ed25519", true, ["sign"]);
    var deviceKey = fromBase64url((await crypto.subtle.exportKey("jwk", key)).x);
    var signature = await crypto.subtle.sign("Ed25519", key, requestMessage(deviceKey, timestampMs));
    return {
      token: token,
      device_key: toHex(deviceKey),
      timestamp_ms: timestampMs,
      signature: toHex(new Uint8Array(signature)),
    };
  }

  function recordOf(signedIn) {
    return JSON.stringify({
      v: 1,
      pass: signedIn.pass,
      expires_at_ms: signedIn.expiresAtMs,
      name: signedIn.name,
      avatar_id: signedIn.avatar && signedIn.avatar.id,
      avatar_hash: signedIn.avatar && signedIn.avatar.hash,
    });
  }

  /** A stored sign-in that is still good at `now`, else null. Storage is checked like a peer. */
  function readRecord(text, now) {
    var r;
    try {
      r = JSON.parse(text);
    } catch (e) {
      return null;
    }
    if (!isObject(r) || r.v !== 1 || !isPass(r.pass) || !inDate(r.expires_at_ms, now)) return null;
    if (typeof r.name !== "string" || !r.name || cut(r.name) !== r.name) return null;
    var avatar = null;
    if (r.avatar_id !== null || r.avatar_hash !== null) {
      if (typeof r.avatar_id !== "string" || !SNOWFLAKE.test(r.avatar_id)) return null;
      if (typeof r.avatar_hash !== "string" || !AVATAR.test(r.avatar_hash)) return null;
      avatar = { id: r.avatar_id, hash: r.avatar_hash };
    }
    return { pass: r.pass, expiresAtMs: r.expires_at_ms, name: r.name, avatar: avatar };
  }

  function avatarUrl(avatar) {
    return "https://cdn.discordapp.com/avatars/" + avatar.id + "/" + avatar.hash + ".png?size=64";
  }

  // A browser may refuse storage, and then localStorage throws.
  var store = {
    get: function (key) {
      try {
        return localStorage.getItem(key);
      } catch (e) {
        return null;
      }
    },
    set: function (key, value) {
      try {
        localStorage.setItem(key, value);
      } catch (e) {}
    },
    remove: function (key) {
      try {
        localStorage.removeItem(key);
      } catch (e) {}
    },
  };

  var pageKey = null;

  /** The page's 32-byte Ed25519 seed, made on first use. The room knows the page by it. */
  function identity() {
    var hex = store.get(IDENTITY) || pageKey;
    if (!/^[0-9a-f]{64}$/.test(hex || "")) {
      hex = toHex(crypto.getRandomValues(new Uint8Array(32)));
      store.set(IDENTITY, hex);
    }
    pageKey = hex;
    return fromHex(hex);
  }

  /** The stored sign-in, or null. One that is bad or out of date is deleted. */
  function stored() {
    var text = store.get(SIGN_IN);
    if (text === null) return null;
    var signedIn = readRecord(text, Date.now());
    if (!signedIn) store.remove(SIGN_IN);
    return signedIn;
  }

  /** The bytes of the pass the next join shows, empty when signed out. */
  function passBytes() {
    var signedIn = stored();
    return signedIn ? fromHex(signedIn.pass) : new Uint8Array(0);
  }

  /** A failure with a sentence of its own. */
  function Refusal(sentence) {
    this.sentence = sentence;
  }

  function request(url, init) {
    return fetch(url, Object.assign({
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: "error",
      cache: "no-store",
      signal: AbortSignal.timeout(TIMEOUT_MS),
    }, init));
  }

  async function discord(url, init) {
    var response = await request(url, init);
    if (!response.ok) throw new Refusal(FAILED);
    return response.json();
  }

  function checked(value) {
    if (value === null) throw new Refusal(FAILED);
    return value;
  }

  async function askForPass(body) {
    var response;
    try {
      response = await request(PASS_URL, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
    } catch (e) {
      // The zone's rate limit answers without CORS headers, so it ends here too.
      throw new Refusal(UNREACHABLE);
    }
    var answer = await response.json();
    if (response.ok) return answer;
    throw new Refusal(answer && answer.error === "stale_timestamp" ? CLOCK : FAILED);
  }

  /** Trades Discord's code for a pass. The token lives in this call and nowhere else. */
  async function exchange(code, verifier, redirect) {
    var token = checked(tokenFrom(await discord(TOKEN_URL, {
      method: "POST",
      body: new URLSearchParams({
        grant_type: "authorization_code",
        code: code,
        client_id: CLIENT_ID,
        redirect_uri: redirect,
        code_verifier: verifier,
      }),
    })));
    var profile = checked(profileFrom(await discord(PROFILE_URL, { headers: { authorization: "Bearer " + token } })));
    var body = await passRequest(token, identity(), Date.now());
    var issued = checked(passFrom(await askForPass(body), Date.now(), body.device_key));
    return { pass: issued.pass, expiresAtMs: issued.expiresAtMs, name: profile.name, avatar: profile.avatar };
  }

  async function signsWithEd25519() {
    try {
      await passRequest("probe", new Uint8Array(32), 0);
      return true;
    } catch (e) {
      return false;
    }
  }

  // window.moshPage. run() gives account, signIn and cancel their work where sign-in is offered.
  var page = {
    store: store,
    identity: identity,
    passBytes: passBytes,
    account: function () { return null; },
    signIn: function () {},
    cancel: function () {},
    onChange: null,
  };

  // SignIn, the whole of what the row shows:
  //   { kind: "signed-out" }
  //   { kind: "waiting", state, verifier }          Discord's window is open
  //   { kind: "finishing" }                         trading the code for a pass
  //   { kind: "signed-in", pass, expiresAtMs, name, avatar }
  // and `failure`, one line about the last attempt.
  // `arrival` is "sign-in" for a visitor the old address sent here to sign in, else "plain".
  function run(redirect, arrival) {
    var $ = function (id) { return document.getElementById(id); };
    var state;
    var failure = "";

    function render() {
      // join.js disables Listen as it is pressed, and from then on sign-in is not the first step.
      var first = arrival === "sign-in" && !$("listen").disabled;
      $("discord-out").hidden = state.kind !== "signed-out";
      $("discord-first").hidden = !first;
      $("discord-lead").hidden = first;
      $("discord-why").hidden = !first;
      $("discord-in").className = first ? "btn" : "btn quiet";
      $("discord-next").hidden = !(first && state.kind === "signed-in");
      var busy = busyOf(state);
      $("discord-wait").hidden = !busy;
      $("discord-cancel").hidden = state.kind !== "waiting";
      $("discord-wait-text").textContent = busy ? busy.line : "";
      $("discord-user").hidden = state.kind !== "signed-in";
      $("discord-failure").hidden = !failure;
      $("discord-failure").textContent = failure;
      if (state.kind !== "signed-in") return;
      $("discord-name").textContent = state.name;
      var picture = $("discord-avatar");
      picture.hidden = !state.avatar;
      if (state.avatar && picture.getAttribute("src") !== avatarUrl(state.avatar)) picture.src = avatarUrl(state.avatar);
      $("discord-renew").hidden = state.expiresAtMs - Date.now() >= DAY_MS;
    }

    function show(next, sentence) {
      state = next;
      failure = sentence || "";
      render();
      if (page.onChange) page.onChange();
    }

    /** Where the row rests: signed in while storage holds a good pass. */
    function resting() {
      var signedIn = stored();
      return signedIn ? Object.assign({ kind: "signed-in" }, signedIn) : { kind: "signed-out" };
    }

    function signIn() {
      // One at a time: a second window would drop the first one's answer, and a press while the
      // code is traded would drop the exchange.
      if (busyOf(state)) return;
      // Opened now, inside the press, or the browser blocks it. Its opener is cut before it
      // leaves this origin, so Discord's page gets no handle on this one. The browser then lets
      // this page neither see the window close nor close it, so Cancel only forgets the attempt.
      var popup = window.open("", "_blank", "popup,width=500,height=800");
      if (!popup) return show(resting(), BLOCKED);
      popup.opener = null;
      var waiting = { kind: "waiting", state: secret(), verifier: secret() };
      show(waiting);
      challengeOf(waiting.verifier).then(function (challenge) {
        if (state === waiting) popup.location.replace(authorizeUrl(redirect, waiting.state, challenge));
      });
    }

    function cancel() {
      if (state.kind === "waiting") show(resting());
    }

    function finish(code, verifier) {
      var finishing = { kind: "finishing" };
      show(finishing);
      exchange(code, verifier, redirect).then(
        function (signedIn) {
          if (state !== finishing) return;
          store.set(SIGN_IN, recordOf(signedIn));
          var next = resting();
          show(next, next.kind === "signed-in" ? "" : NOT_KEPT);
        },
        function (error) {
          if (state === finishing) show(resting(), error instanceof Refusal ? error.sentence : FAILED);
        },
      );
    }

    new BroadcastChannel(CHANNEL).onmessage = function (event) {
      if (state.kind !== "waiting") return;
      var answer = answerFrom(event.data, state.state);
      if (!answer) return;
      if (answer.error) return show(resting(), answer.error === "access_denied" ? CANCELLED : FAILED);
      finish(answer.code, state.verifier);
    };
    function rest() {
      if (state.kind === "signed-in" || state.kind === "signed-out") show(resting(), failure);
    }
    // Another tab signed in or out.
    window.addEventListener("storage", rest);
    // The page came back from the back/forward cache, where no storage event reaches it.
    window.addEventListener("pageshow", rest);
    // The pass may have run out, or come into its last day, while the tab sat open.
    window.addEventListener("focus", rest);
    $("listen").addEventListener("click", render);
    $("discord-in").addEventListener("click", signIn);
    $("discord-renew").addEventListener("click", signIn);
    $("discord-cancel").addEventListener("click", cancel);
    $("discord-signout").addEventListener("click", function () {
      store.remove(SIGN_IN);
      show({ kind: "signed-out" });
    });
    page.account = function () {
      var signedIn = stored();
      return { name: signedIn ? signedIn.name : null, busy: busyOf(state) };
    };
    page.signIn = signIn;
    page.cancel = cancel;
    show(resting());
    $("discord").hidden = false;
  }

  /** Where the row would be: what this browser lacks, so that sign-in never goes missing unsaid. */
  function unable(missing) {
    var line = document.getElementById("discord-unable");
    line.textContent = "Update your browser to sign in with Discord. This one lacks " + missing + ".";
    line.hidden = false;
  }

  function main() {
    window.moshPage = page;
    var invite = document.getElementById("invite");
    // As join.js: a framed copy does nothing, and without an invite there is nothing to join.
    if (window.top !== window.self || invite.hidden) return;
    // join.js put the same invite at audiomosh.party into this link.
    if (LIVE && location.origin === OLD_ORIGIN) document.getElementById("moved-row").hidden = false;
    var redirect = redirectFor(location.origin, location.hostname, LIVE);
    if (!redirect) return;
    if (typeof BroadcastChannel !== "function") return unable("BroadcastChannel");
    var arrival = invite.getAttribute("data-arrival") === "sign-in" ? "sign-in" : "plain";
    signsWithEd25519().then(function (works) {
      if (works) run(redirect, arrival);
      else unable("Ed25519 in Web Crypto");
    });
  }

  if (typeof module === "object" && module.exports) {
    module.exports = {
      answerFrom: answerFrom,
      authorizeUrl: authorizeUrl,
      avatarUrl: avatarUrl,
      challengeOf: challengeOf,
      passFrom: passFrom,
      passRequest: passRequest,
      profileFrom: profileFrom,
      readRecord: readRecord,
      recordOf: recordOf,
      redirectFor: redirectFor,
      requestMessage: requestMessage,
      secret: secret,
      tokenFrom: tokenFrom,
    };
  } else {
    main();
  }
})();
