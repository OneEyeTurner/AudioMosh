// "Sign in with Discord" on the invite page, so that the host's Discord friend walks in
// (docs/design/discord-friends.md, Sign in on the invite page), and the list of Discord friends
// whose rooms the visitor can listen to (docs/design/friend-directory.md, The web page). Discord's
// page opens in a window of its own and discord/callback.js sends the answer back here. The page
// keeps the pass the service signs for its key, with the Discord name and picture, and the names
// and device keys of the friends the directory lists. It never keeps the token.
//
// listen.js reads window.moshPage for the page's key and pass, and for the sign-in. account() is
// null where it is not offered, else { name, busy }: name is null when signed out, and busy is null
// unless a sign-in is under way, then { kind: "waiting" | "finishing", line }. signIn() opens
// Discord, inside a click, and cancel() forgets a waiting one. onChange is called whenever the row
// changes. loadListener() imports listen.js, which asks the friends' devices and joins their rooms.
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
  var RELATIONSHIPS_URL = "https://discord.com/api/v10/users/@me/relationships";
  var PASS_URL = "https://api.audiomosh.party/v1/pass";
  var DIRECTORY_URL = "https://api.audiomosh.party/v1/directory";
  var REMOVE_URL = "https://api.audiomosh.party/v1/directory/remove";
  // What a sign-in asks Discord for. Only the second reads the friends list.
  var SCOPE = "identify";
  var FRIENDS_SCOPE = "identify relationships.read";
  var IDENTITY = "audiomosh.web.identity";
  var SIGN_IN = "audiomosh.web.discord";
  var FRIENDS = "audiomosh.web.friends";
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
  var KEY = /^[0-9a-f]{64}$/;
  var NAME_CHARS = 64;
  // MAX_ANSWERED and MAX_ANSWER_BYTES in crates/mosh-core/src/directory.rs, and MAX_LISTED,
  // MAX_NAME_CHARS and MAX_RELATIONSHIPS_BYTES in friends.rs beside it.
  var MAX_ANSWERED = 128;
  var MAX_ANSWER_BYTES = 64 * 1024;
  var MAX_LISTED = 4;
  var FRIEND_NAME_CHARS = 32;
  var MAX_RELATIONSHIPS_BYTES = 4 * 1024 * 1024;
  // A friend's app answers one device 4 times and then once in 15 s, so presses closer together
  // than this would make live rooms vanish.
  var LOOK_AGAIN_MS = 20000;
  // PKCS #8 for an Ed25519 private key is this header and then the 32-byte seed (RFC 8410).
  var PKCS8_HEADER = "302e020100300506032b657004220420";

  var BLOCKED = "Your browser blocked the sign-in window. Allow pop-ups for this page, then try again.";
  var CANCELLED = "Discord sign-in was cancelled.";
  var CLOCK = "Set this computer's clock, then sign in again.";
  var UNREACHABLE = "AudioMosh's sign-in service could not be reached. Try again in a minute.";
  var NOT_KEPT = "This browser would not keep the sign-in. Allow this site to store data, then try again.";
  var FAILED = "Discord sign-in did not work. Try again.";
  var NO_FRIENDS_SCOPE = "Discord did not share your friends list. Sign in again to go on without it.";
  var NOT_REMOVED = "AudioMosh's sign-in service could not be reached. Friends can still find this browser for up to 8 days.";

  // What signing in shares. It is written here alone, and shown beside every control that asks
  // Discord for the friends list.
  var SHARING = "AudioMosh sees your Discord account, name, picture and friends list. It uses the list to find friends who use AudioMosh, and keeps their names in this browser, not on a server. Its sign-in service keeps this browser's AudioMosh key for about a week so those friends can find you. The host of a room you join sees your Discord account. Sign out to remove it.";

  // The lines of the friends list.
  var GETTING = "Getting your friends list\u2026";
  var NOT_READ = "Your friends list could not be read. Press Find new friends to try again.";
  var NONE_LISTED = "None of your Discord friends is signed in to AudioMosh yet.";
  var LOOKING = "Looking for friends\u2026";
  var NONE_OPEN = "No friend has AudioMosh open right now.";
  var ELSEWHERE = "You are listening in another tab. Press Look again once you leave that room.";
  var OLD_LISTENER = "Reload this page to see friends' rooms.";
  var NOT_LOADED = "AudioMosh's listener could not load. Reload this page.";
  var ASK_FOR_LINK = "Ask for an invite link to join.";
  var IS_OPEN = "Has AudioMosh open";

  // What the friends list and its sharing sentence stand in. A cached index.html from before them
  // has none, and then the page asks Discord for no friends list.
  var SHARING_IDS = ["discord-shares", "knock-shares", "see-shares", "find-shares", "renew-shares"];
  var FRIENDS_IDS = ["home", "friends", "friends-note", "friends-list", "friends-see", "see-friends", "friends-more", "look-again", "find-friends"].concat(SHARING_IDS);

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

  function authorizeUrl(redirect, state, challenge, scope) {
    var query = new URLSearchParams({
      response_type: "code",
      client_id: CLIENT_ID,
      redirect_uri: redirect,
      scope: scope,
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

  /** Whether Discord's token answer grants the friends list. */
  function friendsScopeFrom(body) {
    return isObject(body) && typeof body.scope === "string" && body.scope.split(" ").indexOf("relationships.read") >= 0;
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

  /** `domain`, the device key, the time as a big-endian u64, and `tail`: what the page key signs
   * for the pass service and the friend directory. */
  function signedMessage(domain, deviceKey, timestampMs, tail) {
    var head = new TextEncoder().encode(domain);
    var out = new Uint8Array(head.length + 40 + tail.length);
    out.set(head, 0);
    out.set(deviceKey, head.length);
    new DataView(out.buffer).setBigUint64(head.length + 32, BigInt(timestampMs));
    out.set(tail, head.length + 40);
    return out;
  }

  /** mosh_core::pass::request_message: what the page key signs to ask for a pass. */
  function requestMessage(deviceKey, timestampMs) {
    return signedMessage("audiomosh-pass-request-v1", deviceKey, timestampMs, new Uint8Array(0));
  }

  async function tokenHash(token) {
    return new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token)));
  }

  /** The body of a signed request: the page key's public half, the time and its signature over
   * them, under `domain` and with `tail`, from the key's 32-byte `seed`. */
  async function signed(domain, seed, timestampMs, tail) {
    var pkcs8 = fromHex(PKCS8_HEADER + toHex(seed));
    var key = await crypto.subtle.importKey("pkcs8", pkcs8, "Ed25519", true, ["sign"]);
    var deviceKey = fromBase64url((await crypto.subtle.exportKey("jwk", key)).x);
    var signature = await crypto.subtle.sign("Ed25519", key, signedMessage(domain, deviceKey, timestampMs, tail));
    return {
      device_key: toHex(deviceKey),
      timestamp_ms: timestampMs,
      signature: toHex(new Uint8Array(signature)),
    };
  }

  /** The body of `POST /v1/pass`. */
  async function passRequest(token, seed, timestampMs) {
    var body = await signed("audiomosh-pass-request-v1", seed, timestampMs, new Uint8Array(0));
    return Object.assign({ token: token }, body);
  }

  /** The body of `POST /v1/directory`: mosh_core::directory::check_in_message, signed. */
  async function checkInRequest(token, seed, timestampMs) {
    var body = await signed("audiomosh-directory-v1", seed, timestampMs, await tokenHash(token));
    return Object.assign({ token: token }, body);
  }

  /** The body of `POST /v1/directory/remove` for this device, which carries no token. */
  function removeRequest(seed, timestampMs) {
    return signed("audiomosh-directory-remove-v1", seed, timestampMs, new Uint8Array(0));
  }

  /** A Discord id as its plain decimal digits, or null. mosh_core's FriendId::parse. */
  function snowflake(text) {
    if (typeof text !== "string" || !/^[0-9]{1,20}$/.test(text)) return null;
    var id = BigInt(text);
    return id > 0n && id < 1n << 64n ? String(id) : null;
  }

  /** A friend's name as a friends file keeps it, else "". */
  function friendName(value) {
    if (typeof value !== "string") return "";
    var name = value.trim();
    return Array.from(name).length <= FRIEND_NAME_CHARS && !/\p{Cc}/u.test(name) ? name : "";
  }

  /** The names in Discord's answer to the friends request, by id, or null when it is no list.
   * mosh_core's parse_relationships takes the same ones. */
  function namesFrom(text) {
    var entries;
    try {
      entries = JSON.parse(text);
    } catch (e) {
      return null;
    }
    if (!Array.isArray(entries)) return null;
    var names = new Map();
    entries.forEach(function (entry) {
      if (!isObject(entry) || entry.type !== 1 || !isObject(entry.user)) return;
      var id = snowflake(entry.user.id);
      if (id !== null && !names.has(id)) names.set(id, friendName(entry.user.global_name) || friendName(entry.user.username));
    });
    return names;
  }

  /** The friends in `entries` that read, as mosh_core::directory::parse_answer reads them: each id
   * once with 1 to 4 keys, each key of one friend once, and 128 keys in all. */
  function friendsIn(entries, nameOf) {
    var friends = [];
    var seen = new Set();
    var room = MAX_ANSWERED;
    entries.forEach(function (entry) {
      if (!isObject(entry) || !Array.isArray(entry.devices)) return;
      var id = snowflake(entry.id);
      if (id === null || seen.has(id)) return;
      var keys = entry.devices.filter(function (key) { return typeof key === "string" && KEY.test(key); });
      var devices = Array.from(new Set(keys)).slice(0, Math.min(MAX_LISTED, room));
      if (!devices.length) return;
      seen.add(id);
      room -= devices.length;
      friends.push({ id: id, name: friendName(nameOf(entry, id)), devices: devices });
    });
    return friends;
  }

  /** The friends the directory's answer lists, with their names, or null when it does not read. */
  function listedFrom(text, names) {
    var body;
    try {
      body = JSON.parse(text);
    } catch (e) {
      return null;
    }
    if (!isObject(body) || !Number.isInteger(body.expires_at_ms) || body.expires_at_ms < 0 || !Array.isArray(body.friends)) return null;
    return friendsIn(body.friends, function (entry, id) { return names.get(id); });
  }

  function friendsRecordOf(friends) {
    return JSON.stringify({ v: 1, friends: friends });
  }

  /** The friends a stored record holds, or null. Storage is checked like a peer. */
  function readFriends(text) {
    var r;
    try {
      r = JSON.parse(text);
    } catch (e) {
      return null;
    }
    if (!isObject(r) || r.v !== 1 || !Array.isArray(r.friends)) return null;
    return friendsIn(r.friends, function (entry) { return entry.name; });
  }

  /** The devices to ask, in order: every friend's first key before any friend's second. */
  function askOrder(friends) {
    var out = [];
    for (var rank = 0; rank < MAX_LISTED; rank++) {
      friends.forEach(function (friend) {
        if (friend.devices[rank]) out.push(friend.devices[rank]);
      });
    }
    return out;
  }

  /** `friends` with the keys that answered at the front of their friend's list, and the friends
   * who answered at the front, so that the next round asks them first. */
  function answeredFirst(friends, answered) {
    var here = new Set(answered);
    function first(list, test) {
      return list.filter(test).concat(list.filter(function (item) { return !test(item); }));
    }
    var sorted = friends.map(function (friend) {
      return { id: friend.id, name: friend.name, devices: first(friend.devices, function (key) { return here.has(key); }) };
    });
    return first(sorted, function (friend) { return here.has(friend.devices[0]); });
  }

  /** The Discord id in a pass, in hex. */
  function accountOf(pass) {
    return pass.slice(44, 60);
  }

  function recordOf(signedIn) {
    return JSON.stringify({
      v: 1,
      pass: signedIn.pass,
      expires_at_ms: signedIn.expiresAtMs,
      name: signedIn.name,
      avatar_id: signedIn.avatar && signedIn.avatar.id,
      avatar_hash: signedIn.avatar && signedIn.avatar.hash,
      friends_scope: signedIn.friendsScope === true,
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
    // Absent in a record an older script wrote.
    return { pass: r.pass, expiresAtMs: r.expires_at_ms, name: r.name, avatar: avatar, friendsScope: r.friends_scope === true };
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

  /** The stored sign-in, or null. One that is bad or out of date is deleted. The friends record
   * lives only beside a sign-in, so without one it is deleted too. */
  function stored() {
    var text = store.get(SIGN_IN);
    var signedIn = text === null ? null : readRecord(text, Date.now());
    if (!signedIn) {
      store.remove(SIGN_IN);
      store.remove(FRIENDS);
    }
    return signedIn;
  }

  /** The friends the page keeps, or null when there is no record of them. */
  function storedFriends() {
    if (!stored()) return null;
    var text = store.get(FRIENDS);
    if (text === null) return null;
    var friends = readFriends(text);
    if (!friends) store.remove(FRIENDS);
    return friends;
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

  function post(body) {
    return { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) };
  }

  /** The text of an answer that is ok and at most `max` characters long. Throws on any other. */
  async function textOf(url, init, max) {
    var response = await request(url, init);
    var text = response.ok ? await response.text() : null;
    if (text === null || text.length > max) throw new Refusal(FAILED);
    return text;
  }

  /** The Discord friends the directory lists, with their names, or null. Reading the directory
   * files this browser's key in it. `current` says whether the sign-in still stands. */
  async function listFriends(token, current) {
    try {
      var body = await checkInRequest(token, identity(), Date.now());
      // Signed out while the key was signing: file nothing.
      if (!current()) return null;
      var answers = await Promise.all([
        textOf(RELATIONSHIPS_URL, { headers: { authorization: "Bearer " + token } }, MAX_RELATIONSHIPS_BYTES),
        textOf(DIRECTORY_URL, post(body), MAX_ANSWER_BYTES),
      ]);
      var names = namesFrom(answers[0]);
      return names && listedFrom(answers[1], names);
    } catch (e) {
      return null;
    }
  }

  /** Trades Discord's code for a pass, hands it to `keep`, and then reads the friends list. The
   * token lives in this call and nowhere else. `keep` gives null unless the sign-in is stored:
   * only a stored sign-in shows Sign out, which is what takes this browser's key back. */
  async function exchange(code, verifier, redirect, keep) {
    var answer = await discord(TOKEN_URL, {
      method: "POST",
      body: new URLSearchParams({
        grant_type: "authorization_code",
        code: code,
        client_id: CLIENT_ID,
        redirect_uri: redirect,
        code_verifier: verifier,
      }),
    });
    var token = checked(tokenFrom(answer));
    var profile = checked(profileFrom(await discord(PROFILE_URL, { headers: { authorization: "Bearer " + token } })));
    var body = await passRequest(token, identity(), Date.now());
    var issued = checked(passFrom(await askForPass(body), Date.now(), body.device_key));
    var friendsScope = friendsScopeFrom(answer);
    var kept = keep({ pass: issued.pass, expiresAtMs: issued.expiresAtMs, name: profile.name, avatar: profile.avatar, friendsScope: friendsScope });
    if (kept && friendsScope) kept.done(await listFriends(token, kept.current));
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
    loadListener: function () { return import("./listen/listen.js"); },
  };

  // SignIn, the whole of what the row shows:
  //   { kind: "signed-out" }
  //   { kind: "waiting", state, verifier, scope }   Discord's window is open
  //   { kind: "finishing" }                         trading the code for a pass
  //   { kind: "signed-in", pass, expiresAtMs, name, avatar, friendsScope }
  // and `failure`, one line about the last attempt.
  // `arrival` is "sign-in" for a visitor the old address sent here to sign in, else "plain".
  // `invited` says the link holds an invite. `listing` says the page has the friends list's parts.
  function run(redirect, arrival, invited, listing) {
    var $ = function (id) { return document.getElementById(id); };
    var state;
    var failure = "";
    // Set once Discord refuses the friends list, for as long as the page is open.
    var narrow = false;
    // The pass whose friends list is being read now, else "", and whether the last read failed.
    var getting = "";
    var unread = false;
    // The friends list's rounds of asks. `view` is what the last one heard, `asked` the sign-in
    // and devices it was for, and `askFailure` why it did not run.
    var view = null;
    var asked = "";
    var askFailure = "";
    var asking = false;
    var again = false;
    var cooling = false;
    var drawn = "";

    function render() {
      // join.js disables Listen as it is pressed, and from then on sign-in is not the first step.
      var first = arrival === "sign-in" && !$("listen").disabled;
      $("discord-out").hidden = state.kind !== "signed-out";
      $("discord-first").hidden = !first;
      $("discord-lead").hidden = first || !invited;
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
      var renewing = state.kind === "signed-in" && state.expiresAtMs - Date.now() < DAY_MS;
      if (listing) $("renew-shares").hidden = !(renewing && state.friendsScope);
      if (state.kind !== "signed-in") return;
      $("discord-name").textContent = state.name;
      var picture = $("discord-avatar");
      picture.hidden = !state.avatar;
      if (state.avatar && picture.getAttribute("src") !== avatarUrl(state.avatar)) picture.src = avatarUrl(state.avatar);
      $("discord-renew").hidden = !renewing;
    }

    function show(next, sentence) {
      state = next;
      failure = sentence || "";
      render();
      openList();
      if (page.onChange) page.onChange();
    }

    /** Where the row rests: signed in while storage holds a good pass. */
    function resting() {
      var signedIn = stored();
      return signedIn ? Object.assign({ kind: "signed-in" }, signedIn) : { kind: "signed-out" };
    }

    // `renew` keeps to what the sign-in was granted. Every other press asks for the friends list.
    function signIn(renew) {
      // One at a time: a second window would drop the first one's answer, and a press while the
      // code is traded would drop the exchange.
      if (busyOf(state)) return;
      // Opened now, inside the press, or the browser blocks it. Its opener is cut before it
      // leaves this origin, so Discord's page gets no handle on this one. The browser then lets
      // this page neither see the window close nor close it, so Cancel only forgets the attempt.
      var popup = window.open("", "_blank", "popup,width=500,height=800");
      if (!popup) return show(resting(), BLOCKED);
      popup.opener = null;
      var signedIn = stored();
      var friends = listing && !narrow && (!renew || Boolean(signedIn && signedIn.friendsScope));
      var waiting = { kind: "waiting", state: secret(), verifier: secret(), scope: friends ? FRIENDS_SCOPE : SCOPE };
      show(waiting);
      challengeOf(waiting.verifier).then(function (challenge) {
        if (state === waiting) popup.location.replace(authorizeUrl(redirect, waiting.state, challenge, waiting.scope));
      });
    }

    function cancel() {
      if (state.kind === "waiting") show(resting());
    }

    function finish(code, verifier) {
      var finishing = { kind: "finishing" };
      show(finishing);
      // Stores the sign-in, shows it, and says what the friends list may do next.
      function keep(signedIn) {
        if (state !== finishing) return null;
        var before = stored();
        // Another account's friends, or a list Discord no longer grants, do not stay.
        if (before && (!signedIn.friendsScope || accountOf(before.pass) !== accountOf(signedIn.pass))) {
          store.remove(FRIENDS);
          view = null;
        }
        store.set(SIGN_IN, recordOf(signedIn));
        var current = function () {
          var now = stored();
          return now !== null && now.pass === signedIn.pass;
        };
        var kept = current();
        getting = kept && signedIn.friendsScope ? signedIn.pass : "";
        unread = false;
        show(resting(), kept ? "" : NOT_KEPT);
        if (!kept) return null;
        return {
          current: current,
          done: function (friends) {
            if (getting === signedIn.pass) getting = "";
            if (current()) {
              // A list from before stays, and the line says this one did not come.
              unread = !friends;
              if (friends) store.set(FRIENDS, friendsRecordOf(friends));
            }
            openList();
          },
        };
      }
      exchange(code, verifier, redirect, keep).catch(function (error) {
        if (state === finishing) show(resting(), error instanceof Refusal ? error.sentence : FAILED);
      });
    }

    function signOut() {
      // Forgotten here at once, whatever the network does.
      store.remove(SIGN_IN);
      store.remove(FRIENDS);
      view = null;
      asked = askFailure = getting = "";
      unread = false;
      show({ kind: "signed-out" });
      removeFromDirectory();
    }

    /** Takes this browser's key out of the directory. The page holds no token by now, so this is
     * the one device, signed with its own key. */
    async function removeFromDirectory() {
      try {
        var init = post(await removeRequest(identity(), Date.now()));
        // The tab may close or reload right after the press.
        var response = await request(REMOVE_URL, Object.assign(init, { keepalive: true }));
        if (response.ok) return;
      } catch (e) {}
      if (state.kind === "signed-out") show(state, NOT_REMOVED);
    }

    /** Draws the friends list, and asks the devices if this sign-in has not asked them yet. */
    function openList() {
      if (!listing) return;
      var signedIn = stored();
      var friends = storedFriends();
      if (signedIn && friends && friends.length && getting !== signedIn.pass && roundFor(signedIn, friends) !== asked) ask();
      drawList();
    }

    function roundFor(signedIn, friends) {
      return signedIn.pass + askOrder(friends).sort().join();
    }

    /** One round of asks over the kept devices. A press or a new list during a round asks for one
     * more after it. */
    function ask() {
      var signedIn = stored();
      var friends = storedFriends();
      if (!signedIn || !friends || !friends.length) return;
      asked = roundFor(signedIn, friends);
      if (asking) {
        again = true;
        return;
      }
      asking = true;
      askFailure = "";
      drawList();
      page.loadListener().then(function (listener) {
        if (typeof listener.askFriends !== "function") throw new Refusal(OLD_LISTENER);
        return listener.askFriends(askOrder(friends), friends.map(function (f) { return f.id; }), heard);
      }).then(function (result) {
        if (result && result.busy) {
          askFailure = ELSEWHERE;
          return;
        }
        cooling = true;
        setTimeout(function () {
          cooling = false;
          drawList();
        }, LOOK_AGAIN_MS);
      }).catch(function (error) {
        askFailure = error instanceof Refusal ? error.sentence : NOT_LOADED;
      }).then(function () {
        asking = false;
        if (again) {
          again = false;
          ask();
        }
        drawList();
      });
    }

    /** What the round has heard so far. The keys that answered move to the front of the record. */
    function heard(next) {
      var friends = storedFriends();
      if (!friends) return;
      view = next;
      var sorted = answeredFirst(friends, next.answered);
      if (friendsRecordOf(sorted) !== friendsRecordOf(friends)) store.set(FRIENDS, friendsRecordOf(sorted));
      drawList();
    }

    /** What the list shows, from the sign-in, the record and the last round. Only friends the
     * record names are shown, under the name the record gives them. */
    function listNow() {
      var signedIn = stored();
      if (!signedIn) return null;
      // Once Discord has refused the list, this page would ask for less: the offer would do nothing.
      if (!signedIn.friendsScope) return { see: !narrow, more: false, note: narrow ? NO_FRIENDS_SCOPE : "", rooms: [], open: [] };
      var friends = storedFriends();
      var names = new Map((friends || []).map(function (f) { return [f.id, f.name || "A friend"]; }));
      var known = function (id) { return names.has(id); };
      var rooms = ((view && view.rooms) || []).map(function (room) {
        var host = room.host && known(room.host.friend) ? room.host : null;
        var others = room.friends.filter(function (id) { return known(id) && (!host || id !== host.friend); }).map(function (id) { return names.get(id); });
        others.sort();
        return {
          key: room.key,
          host: host ? names.get(host.friend) : null,
          others: others,
          count: room.headcount + " of " + room.capacity,
          device: host && room.walkIn ? host.device : null,
        };
      }).filter(function (room) { return room.host !== null || room.others.length; });
      rooms.sort(function (a, b) {
        return (a.host === null) - (b.host === null) || String(a.host).localeCompare(String(b.host)) || a.key.localeCompare(b.key);
      });
      var open = ((view && view.open) || []).filter(known).map(function (id) { return names.get(id); });
      open.sort();
      var note = askFailure;
      if (getting === signedIn.pass) note = GETTING;
      else if (!friends || unread) note = NOT_READ;
      else if (!friends.length) note = NONE_LISTED;
      else if (!note && !rooms.length && !open.length) note = asking ? LOOKING : NONE_OPEN;
      return { see: false, more: true, note: note, rooms: rooms, open: open, look: Boolean(friends && friends.length), off: asking || cooling };
    }

    function element(tag, className, text) {
      var made = document.createElement(tag);
      if (className) made.className = className;
      if (text) made.textContent = text;
      return made;
    }

    function roomItem(room) {
      var item = element("li", "friend-room");
      // Names are another person's text: each is set apart from the words around it.
      var title = element("p", "friend-title");
      var named = element("bdi", "", room.host === null ? room.others[0] : room.host);
      if (room.host === null) title.append("A room with ", named);
      else title.append(named, "'s room");
      item.append(title, element("p", "muted", room.count));
      var others = room.host === null ? room.others.slice(1) : room.others;
      if (others.length) {
        var also = element("p", "muted");
        also.append("With ");
        others.forEach(function (name, i) {
          if (i) also.append(", ");
          also.append(element("bdi", "", name));
        });
        item.append(also);
      }
      if (room.device === null) {
        item.append(element("p", "muted", ASK_FOR_LINK));
        return item;
      }
      var button = element("button", "btn", "Listen");
      button.type = "button";
      button.addEventListener("click", function () { listen(room.device); });
      item.append(button);
      return item;
    }

    function openItem(name) {
      var item = element("li", "friend-open");
      item.append(element("bdi", "", name), " ", element("span", "muted", IS_OPEN));
      return item;
    }

    function drawList() {
      if (!listing) return;
      var now = listNow();
      $("friends").hidden = !now;
      if (!now) {
        $("friends-list").replaceChildren();
        drawn = "";
        return;
      }
      $("friends-note").hidden = !now.note;
      $("friends-note").textContent = now.note;
      $("friends-see").hidden = !now.see;
      $("friends-more").hidden = !now.more;
      $("look-again").hidden = !now.look;
      $("look-again").disabled = now.off;
      // The buttons stay the same nodes while nothing changes, so a press is not lost to a redraw.
      var rows = JSON.stringify([now.rooms, now.open]);
      if (rows === drawn) return;
      drawn = rows;
      var list = $("friends-list");
      list.replaceChildren.apply(list, now.rooms.map(roomItem).concat(now.open.map(openItem)));
      list.hidden = !now.rooms.length && !now.open.length;
    }

    /** Listen: joins the room the friend's `device` hosts, in the browser. */
    function listen(device) {
      var signedIn = stored();
      if (!signedIn) return show(resting());
      // Made inside the press: a browser starts audio only within a user activation.
      var context = new AudioContext({ sampleRate: 48000 });
      context.resume();
      page.loadListener().then(function (listener) {
        if (typeof listener.openFriend !== "function") throw new Refusal(OLD_LISTENER);
        return listener.openFriend({ host: device, name: signedIn.name, context: context });
      }).catch(function (error) {
        context.close();
        askFailure = error instanceof Refusal ? error.sentence : NOT_LOADED;
        drawList();
      });
    }

    new BroadcastChannel(CHANNEL).onmessage = function (event) {
      if (state.kind !== "waiting") return;
      var answer = answerFrom(event.data, state.state);
      if (!answer) return;
      // Discord may refuse the whole sign-in over the friends list. The next press leaves it out.
      if (answer.error === "invalid_scope" && state.scope === FRIENDS_SCOPE) {
        narrow = true;
        // Signed in without the list, the friends' part says it.
        var signedIn = stored();
        return show(resting(), signedIn && !signedIn.friendsScope ? "" : NO_FRIENDS_SCOPE);
      }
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
    var press = function () { signIn(false); };
    $("listen").addEventListener("click", render);
    $("discord-in").addEventListener("click", press);
    $("discord-renew").addEventListener("click", function () { signIn(true); });
    $("discord-cancel").addEventListener("click", cancel);
    $("discord-signout").addEventListener("click", signOut);
    if (listing) {
      SHARING_IDS.forEach(function (id) { $(id).textContent = SHARING; });
      $("see-friends").addEventListener("click", press);
      $("find-friends").addEventListener("click", press);
      $("look-again").addEventListener("click", ask);
    }
    page.account = function () {
      var signedIn = stored();
      return { name: signedIn ? signedIn.name : null, busy: busyOf(state) };
    };
    page.signIn = press;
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
    var $ = function (id) { return document.getElementById(id); };
    // As join.js: a framed copy does nothing.
    if (window.top !== window.self) return;
    var invite = $("invite");
    var invited = !invite.hidden;
    var listing = FRIENDS_IDS.every($);
    // Without an invite there is only the friends list to sign in for.
    if (!invited && !listing) return;
    // join.js put the same invite at audiomosh.party into this link.
    if (invited && LIVE && location.origin === OLD_ORIGIN) $("moved-row").hidden = false;
    var redirect = redirectFor(location.origin, location.hostname, LIVE);
    if (!redirect) return;
    if (!invited) {
      // The row stands in the invite's part of the page, which is hidden.
      $("home").append($("discord"), $("discord-unable"));
      $("discord-in").textContent = "Sign in with Discord to see friends' rooms";
    }
    if (typeof BroadcastChannel !== "function") return unable("BroadcastChannel");
    var arrival = invite.getAttribute("data-arrival") === "sign-in" ? "sign-in" : "plain";
    signsWithEd25519().then(function (works) {
      if (works) run(redirect, arrival, invited, listing);
      else unable("Ed25519 in Web Crypto");
    });
  }

  if (typeof module === "object" && module.exports) {
    module.exports = {
      answerFrom: answerFrom,
      answeredFirst: answeredFirst,
      askOrder: askOrder,
      authorizeUrl: authorizeUrl,
      avatarUrl: avatarUrl,
      challengeOf: challengeOf,
      checkInRequest: checkInRequest,
      friendsRecordOf: friendsRecordOf,
      friendsScopeFrom: friendsScopeFrom,
      listedFrom: listedFrom,
      namesFrom: namesFrom,
      passFrom: passFrom,
      passRequest: passRequest,
      profileFrom: profileFrom,
      readFriends: readFriends,
      readRecord: readRecord,
      recordOf: recordOf,
      redirectFor: redirectFor,
      removeRequest: removeRequest,
      requestMessage: requestMessage,
      sharing: SHARING,
      secret: secret,
      tokenFrom: tokenFrom,
    };
  } else {
    main();
  }
})();
