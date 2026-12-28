// Where Discord sends the sign-in window back. It hands the answer to the invite page that opened
// the window, over a channel only this origin can hear, and closes. It keeps nothing.
(function () {
  "use strict";

  var CHANNEL = "audiomosh.discord";
  // 32 bytes in base64url, as signin.js makes it.
  var STATE = /^[A-Za-z0-9_-]{43}$/;
  var CODE = /^[A-Za-z0-9._~-]{1,512}$/;
  var ERROR = /^[a-z_]{1,64}$/;

  /** The message for the invite page from this page's query, or null. */
  function answerIn(search) {
    var query = new URLSearchParams(search);
    var state = query.get("state");
    if (state === null || !STATE.test(state)) return null;
    var error = query.get("error");
    if (error !== null) return ERROR.test(error) ? { state: state, error: error } : null;
    var code = query.get("code");
    return code !== null && CODE.test(code) ? { state: state, code: code } : null;
  }

  function main() {
    if (window.top !== window.self) return;
    var search = location.search;
    // The code leaves the address bar before anything else happens.
    history.replaceState(null, "", location.pathname);
    var answer = answerIn(search);
    if (answer) {
      var channel = new BroadcastChannel(CHANNEL);
      channel.postMessage(answer);
      channel.close();
    }
    window.close();
  }

  if (typeof module === "object" && module.exports) {
    module.exports = { answerIn: answerIn };
  } else {
    main();
  }
})();
