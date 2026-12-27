//! Sign-in by authorization code with PKCE (RFC 7636) and a loopback redirect (RFC 8252): the
//! page the app sends the browser to, and the one request the browser brings back.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use sha2::{Digest, Sha256};

use super::Scopes;

/// Discord's page that asks the user to approve the app.
pub const AUTHORIZE_URL: &str = "https://discord.com/oauth2/authorize";
/// The path of the redirect. The app registers `http://127.0.0.1/callback` with Discord, which
/// takes any port for a loopback address.
pub const CALLBACK_PATH: &str = "/callback";
/// The most bytes of the browser's request line, without its line ending. Nothing after the line
/// is read: the headers hold every cookie the browser keeps for 127.0.0.1, which can be large.
pub const MAX_REQUEST_LINE: usize = 8 * 1024;
/// The most characters of an authorization code. Discord's are about 30.
pub const MAX_CODE_CHARS: usize = 512;

/// Where Discord sends the browser back: the listener on `port`.
pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

/// The proof that whoever exchanges a code is who asked for it. Its verifier stays on this
/// computer until the exchange, so it does not show in `Debug`.
pub struct Pkce {
    verifier: String,
}

impl Pkce {
    /// `random` must be new and unguessable for every sign-in.
    pub fn new(random: [u8; 32]) -> Self {
        Self {
            verifier: BASE64URL_NOPAD.encode(&random),
        }
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    /// The S256 challenge: the base64url of the verifier's SHA-256.
    pub fn challenge(&self) -> String {
        BASE64URL_NOPAD.encode(&Sha256::digest(self.verifier.as_bytes()))
    }
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pkce(..)")
    }
}

/// The value that ties a redirect to the sign-in that asked for it, so no other page or program
/// can hand the app a code.
#[derive(Clone)]
pub struct State(String);

impl State {
    /// `random` must be new and unguessable for every sign-in.
    pub fn new(random: [u8; 16]) -> Self {
        Self(HEXLOWER.encode(&random))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Compares in a time that does not depend on where `text` differs.
    fn matches(&self, text: &str) -> bool {
        let (want, got) = (self.0.as_bytes(), text.as_bytes());
        want.len() == got.len() && want.iter().zip(got).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("State(..)")
    }
}

/// A one-time code to exchange for tokens. It does not show in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthCode(String);

impl AuthCode {
    /// RFC 3986's unreserved characters, which cover every code Discord issues.
    fn parse(text: &str) -> Option<Self> {
        let ok = !text.is_empty() && text.len() <= MAX_CODE_CHARS && text.bytes().all(unreserved);
        ok.then(|| Self(text.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for AuthCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthCode(..)")
    }
}

/// Why Discord sent the browser back without a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The user said no.
    AccessDenied,
    /// Discord would not grant a scope that was asked for.
    InvalidScope,
    Other,
}

/// What one request to the loopback listener was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callback {
    Code(AuthCode),
    Refused(Refusal),
    /// A redirect of some other sign-in, or of none.
    WrongState,
    /// Any path but the callback, such as the browser's ask for an icon.
    NotFound,
    /// Not a `GET`, a line too long, without a code, or not a request at all.
    BadRequest,
}

fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if unreserved(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The page to open in the browser.
pub fn authorize_url(
    client_id: &str,
    redirect_uri: &str,
    scopes: Scopes,
    state: &State,
    pkce: &Pkce,
) -> String {
    format!(
        "{AUTHORIZE_URL}?response_type=code&client_id={}&scope={}&state={}&redirect_uri={}\
         &code_challenge={}&code_challenge_method=S256",
        encode(client_id),
        encode(scopes.param()),
        encode(state.as_str()),
        encode(redirect_uri),
        pkce.challenge(),
    )
}

/// Reads the request line of a request to the loopback listener. `request` starts with that line,
/// and whatever follows its first `\n` is ignored. A line over [`MAX_REQUEST_LINE`] is refused.
/// Nothing Discord's redirect carries is believed until the state is `expected`. Neither a state
/// nor a code holds a character a URL escapes, so none is decoded.
pub fn parse_callback(request: &[u8], expected: &State) -> Callback {
    let line = request.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.len() > MAX_REQUEST_LINE {
        return Callback::BadRequest;
    }
    let Ok(line) = std::str::from_utf8(line) else {
        return Callback::BadRequest;
    };
    let mut parts = line.split(' ');
    let (Some("GET"), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Callback::BadRequest;
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Callback::BadRequest;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != CALLBACK_PATH {
        return Callback::NotFound;
    }
    let (mut state, mut code, mut error) = (None, None, None);
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match key {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return Callback::BadRequest;
        }
    }
    if !state.is_some_and(|s| expected.matches(s)) {
        return Callback::WrongState;
    }
    if let Some(error) = error {
        return Callback::Refused(match error {
            "access_denied" => Refusal::AccessDenied,
            "invalid_scope" => Refusal::InvalidScope,
            _ => Refusal::Other,
        });
    }
    code.and_then(AuthCode::parse)
        .map_or(Callback::BadRequest, Callback::Code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State::new([0xab; 16])
    }

    fn get(target: &str) -> Callback {
        let head = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        parse_callback(head.as_bytes(), &state())
    }

    fn callback(query: &str) -> Callback {
        get(&format!("/callback?{query}"))
    }

    fn good_state() -> String {
        format!("state={}", "ab".repeat(16))
    }

    /// RFC 7636, appendix B.
    #[test]
    fn the_challenge_matches_the_rfc_vector() {
        let pkce = Pkce::new([
            116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212,
            37, 77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
        ]);
        assert_eq!(
            pkce.verifier(),
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
        );
        assert_eq!(
            pkce.challenge(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(pkce.verifier().len(), 43);
        assert_eq!(format!("{pkce:?}"), "Pkce(..)");
    }

    #[test]
    fn the_authorize_url_names_what_discord_needs() {
        let pkce = Pkce::new([1; 32]);
        let url = authorize_url("123", &redirect_uri(5150), Scopes::ALL, &state(), &pkce);
        assert_eq!(
            url,
            format!(
                "https://discord.com/oauth2/authorize?response_type=code&client_id=123\
                 &scope=identify%20relationships.read&state={}\
                 &redirect_uri=http%3A%2F%2F127.0.0.1%3A5150%2Fcallback\
                 &code_challenge={}&code_challenge_method=S256",
                "ab".repeat(16),
                pkce.challenge()
            )
        );
        assert!(!url.contains(pkce.verifier()));
    }

    #[test]
    fn a_redirect_with_the_state_gives_the_code_or_the_refusal() {
        let s = good_state();
        let code = AuthCode::parse("Xy9-_.~z").unwrap();
        assert_eq!(
            callback(&format!("code=Xy9-_.~z&{s}")),
            Callback::Code(code.clone())
        );
        assert_eq!(
            callback(&format!("{s}&extra=1&code=Xy9-_.~z")),
            Callback::Code(code.clone())
        );
        assert_eq!(format!("{code:?}"), "AuthCode(..)");
        for (error, refusal) in [
            ("access_denied", Refusal::AccessDenied),
            ("invalid_scope", Refusal::InvalidScope),
            ("server_error", Refusal::Other),
            ("", Refusal::Other),
        ] {
            assert_eq!(
                callback(&format!("error={error}&error_description=a+b&{s}")),
                Callback::Refused(refusal),
                "{error}"
            );
        }
        // An error wins over a code.
        assert_eq!(
            callback(&format!("code=abc&error=access_denied&{s}")),
            Callback::Refused(Refusal::AccessDenied)
        );
    }

    #[test]
    fn nothing_is_believed_without_the_state() {
        let other = "cd".repeat(16);
        let longer = "ab".repeat(17);
        for query in [
            "code=abc".to_owned(),
            "error=access_denied".to_owned(),
            format!("code=abc&state={other}"),
            format!("error=access_denied&state={other}"),
            format!("error=invalid_scope&state={longer}"),
            "code=abc&state=".to_owned(),
            format!("code=abc&state={}", "AB".repeat(16)),
        ] {
            assert_eq!(callback(&query), Callback::WrongState, "{query}");
        }
        assert_eq!(get("/callback"), Callback::WrongState);
    }

    #[test]
    fn any_other_path_is_not_found() {
        for target in ["/", "/favicon.ico", "/callback/", "/Callback", "//callback"] {
            let target = format!("{target}?code=abc&{}", good_state());
            assert_eq!(get(&target), Callback::NotFound, "{target}");
        }
    }

    #[test]
    fn a_bad_request_is_refused() {
        let s = good_state();
        for query in [
            s.clone(),
            format!("code=&{s}"),
            format!("code=a%20b&{s}"),
            format!("code=a+b&{s}"),
            format!("code=<script>&{s}"),
            format!("code={}&{s}", "a".repeat(MAX_CODE_CHARS + 1)),
            format!("code=a&code=b&{s}"),
            format!("code=a&{s}&{s}"),
        ] {
            assert_eq!(callback(&query), Callback::BadRequest, "{query}");
        }
        assert!(matches!(
            callback(&format!("code={}&{s}", "a".repeat(MAX_CODE_CHARS))),
            Callback::Code(_)
        ));
        for head in [
            format!("POST /callback?code=a&{s} HTTP/1.1"),
            format!("GET /callback?code=a&{s}"),
            format!("GET /callback?code=a&{s} HTTP/1.1 x"),
            format!("GET http://127.0.0.1/callback?code=a&{s} HTTP/1.1"),
            format!("GET /callback?code=a&{s} SPDY/3"),
            format!(
                "GET /callback?code=a&{s}&pad={} HTTP/1.1",
                "x".repeat(MAX_REQUEST_LINE)
            ),
            String::new(),
            "\r\n".to_owned(),
        ] {
            assert_eq!(
                parse_callback(head.as_bytes(), &state()),
                Callback::BadRequest,
                "{head:.60}"
            );
        }
        assert_eq!(
            parse_callback(b"GET /\xff HTTP/1.1\r\n\r\n", &state()),
            Callback::BadRequest
        );
    }

    #[test]
    fn only_the_request_line_counts() {
        let cookies = format!(
            "GET /callback?code=a&{} HTTP/1.1\r\nCookie: {}",
            good_state(),
            "x".repeat(4 * MAX_REQUEST_LINE)
        );
        let got = parse_callback(cookies.as_bytes(), &state());
        assert!(matches!(got, Callback::Code(_)), "{got:?}");
    }
}
