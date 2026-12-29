//! A stand-in for Discord and the pass service on 127.0.0.1, and for the browser between them
//! and the app. It checks what the real ones check: the PKCE verifier against the challenge the
//! browser saw, the redirect URI, the bearer token, and the signature and clock of a request to
//! the pass service, its friend directory's among them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use iroh::{PublicKey, SecretKey, Signature};
use mosh_core::directory::{check_in_message, remove_message};
use mosh_core::ids::PeerId;
use mosh_core::pass::{CLOCK_SKEW_MS, PASS_LIFETIME_MS, request_message};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use super::Config;

/// The application the stub knows.
pub const CLIENT_ID: &str = "1234";
pub const CODE: &str = "code-1";
pub const USER_ID: u64 = 80_351_110_224_678_912;
pub const AVATAR: &str = "0123456789abcdef0123456789abcdef";
/// The one device the stub's directory lists, for friend 11.
pub const LISTED: PeerId = PeerId([0xab; 32]);
/// One blurple pixel.
pub const PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0d\x49\x44\x41\x54\x78\x9c\x63\x88\x48\xfd\xf4\x1f\x00\x05\x77\x02\xaf\x86\x9b\xcb\x5e\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

/// What the stub does and what it saw.
#[derive(Default)]
pub struct Record {
    /// Each `METHOD /path` asked for, in order.
    pub requests: Vec<String>,
    /// The body of the last request of each `METHOD /path`.
    pub bodies: HashMap<String, Vec<u8>>,
    /// The scopes of each address the browser was sent to.
    pub asked: Vec<String>,
    challenge: String,
    redirect_uri: String,
    /// What the next token answer grants.
    granted: String,
    /// The pair of tokens that works now, numbered from 1.
    pub issued: u32,
    pub revoked: Vec<String>,
    /// Answers given instead of the real one, by `METHOD /path`: a status, extra header lines
    /// and a body.
    pub instead: HashMap<String, (u16, String, Vec<u8>)>,
    /// Each `METHOD /path` answered only after [`SLOW`].
    pub slow: HashSet<String>,
}

/// How long a slow answer takes.
pub const SLOW: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub struct Stub {
    base: String,
    record: Arc<Mutex<Record>>,
}

fn service_key() -> SecretKey {
    SecretKey::from_bytes(&[7; 32])
}

/// The public half of the key the stub signs passes with.
pub fn service_public() -> [u8; 32] {
    *service_key().public().as_bytes()
}

pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

struct Request {
    line: String,
    bearer: Option<String>,
    content_type: Option<String>,
    body: Vec<u8>,
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut chunk = [0; 1024];
    let end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8(data[..end].to_vec()).ok()?;
    let header = |name: &str| {
        head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    };
    let length: usize = header("content-length").map_or(0, |v| v.parse().unwrap());
    while data.len() < end + length {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
    }
    let mut parts = head.split_whitespace();
    let (method, target) = (parts.next()?, parts.next()?);
    let path = target.split('?').next()?;
    Some(Request {
        line: format!("{method} {path}"),
        bearer: header("authorization").and_then(|v| Some(v.strip_prefix("Bearer ")?.to_owned())),
        content_type: header("content-type"),
        body: data[end..].to_vec(),
    })
}

type Answer = (u16, String, Vec<u8>);

fn json(status: u16, body: serde_json::Value) -> Answer {
    (status, String::new(), body.to_string().into_bytes())
}

fn refuse(status: u16, error: &str) -> Answer {
    json(status, serde_json::json!({ "error": error }))
}

/// A request a device signed for the pass service.
struct Signed {
    device: [u8; 32],
    token: Option<String>,
}

/// The service's checks of a signed request, in its order. `message` is what its route has the
/// device sign.
fn signed(
    request: &Request,
    message: impl FnOnce(&PeerId, u64, Option<&str>) -> Vec<u8>,
) -> Result<Signed, Answer> {
    if request.content_type.as_deref() != Some("application/json") {
        return Err(refuse(415, "unsupported_media_type"));
    }
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    let hex = |k: &str| {
        HEXLOWER
            .decode(body[k].as_str().unwrap().as_bytes())
            .unwrap()
    };
    let device: [u8; 32] = hex("device_key").try_into().unwrap();
    let signature = Signature::from_bytes(&hex("signature").try_into().unwrap());
    let timestamp = body["timestamp_ms"].as_u64().unwrap();
    let token = body["token"].as_str().map(str::to_owned);
    if unix_ms().abs_diff(timestamp) > CLOCK_SKEW_MS {
        return Err(refuse(400, "stale_timestamp"));
    }
    let message = message(&PeerId(device), timestamp, token.as_deref());
    let verified =
        PublicKey::from_bytes(&device).is_ok_and(|k| k.verify(&message, &signature).is_ok());
    if !verified {
        return Err(refuse(401, "bad_signature"));
    }
    Ok(Signed { device, token })
}

impl Record {
    fn tokens(&mut self) -> Answer {
        self.issued += 1;
        json(
            200,
            serde_json::json!({
                "token_type": "Bearer",
                "access_token": format!("access-{}", self.issued),
                "refresh_token": format!("refresh-{}", self.issued),
                "expires_in": 604_800,
                "scope": self.granted,
            }),
        )
    }

    fn token(&mut self, body: &[u8]) -> Answer {
        let form: HashMap<String, String> =
            url::form_urlencoded::parse(body).into_owned().collect();
        let field = |k: &str| form.get(k).cloned().unwrap_or_default();
        let ok = field("client_id") == CLIENT_ID
            && match field("grant_type").as_str() {
                "authorization_code" => {
                    let challenge = BASE64URL_NOPAD.encode(
                        ring::digest::digest(
                            &ring::digest::SHA256,
                            field("code_verifier").as_bytes(),
                        )
                        .as_ref(),
                    );
                    field("code") == CODE
                        && field("redirect_uri") == self.redirect_uri
                        && challenge == self.challenge
                }
                "refresh_token" => field("refresh_token") == format!("refresh-{}", self.issued),
                _ => false,
            };
        if ok {
            self.tokens()
        } else {
            json(400, serde_json::json!({ "error": "invalid_grant" }))
        }
    }

    fn user(&self, bearer: Option<&str>, then: Answer) -> Answer {
        if bearer == Some(&format!("access-{}", self.issued)) {
            then
        } else {
            json(401, serde_json::json!({ "message": "401: Unauthorized" }))
        }
    }

    /// Whether `token` is the access token that works now.
    fn takes(&self, token: Option<&str>) -> bool {
        token == Some(&format!("access-{}", self.issued))
    }

    /// The pass service's checks, then a pass it signs.
    fn pass(&self, request: &Request) -> Answer {
        let message = |device: &PeerId, at, _: Option<&str>| request_message(device, at).to_vec();
        let asked = match signed(request, message) {
            Ok(asked) => asked,
            Err(refused) => return refused,
        };
        if !self.takes(asked.token.as_deref()) {
            return refuse(401, "discord_refused_token");
        }
        let issued = unix_ms();
        let expires = issued + PASS_LIFETIME_MS;
        let mut pass = b"audiomosh-pass-v1".to_vec();
        pass.push(1);
        pass.extend(1u32.to_be_bytes());
        pass.extend(USER_ID.to_be_bytes());
        pass.extend(asked.device);
        pass.extend(issued.to_be_bytes());
        pass.extend(expires.to_be_bytes());
        let signature = service_key().sign(&pass);
        pass.extend(signature.to_bytes());
        json(
            200,
            serde_json::json!({ "pass": HEXLOWER.encode(&pass), "expires_at_ms": expires }),
        )
    }

    /// The directory's check-in. It lists [`LISTED`] for friend 11 and keeps no row.
    fn check_in(&self, request: &Request) -> Answer {
        let message =
            |device: &PeerId, at, token: Option<&str>| check_in_message(device, at, token.unwrap());
        let asked = match signed(request, message) {
            Ok(asked) => asked,
            Err(refused) => return refused,
        };
        if !self.takes(asked.token.as_deref()) {
            return refuse(401, "discord_refused_token");
        }
        let listed = HEXLOWER.encode(&LISTED.0);
        json(
            200,
            serde_json::json!({
                "expires_at_ms": unix_ms() + PASS_LIFETIME_MS,
                "friends": [{ "id": "11", "devices": [listed] }],
            }),
        )
    }

    /// The directory's removal, of one device or with a token of the account.
    fn remove(&self, request: &Request) -> Answer {
        let asked = match signed(request, remove_message) {
            Ok(asked) => asked,
            Err(refused) => return refused,
        };
        if asked.token.is_some() && !self.takes(asked.token.as_deref()) {
            return refuse(401, "discord_refused_token");
        }
        json(200, serde_json::json!({ "ok": true }))
    }

    fn answer(&mut self, request: &Request) -> Answer {
        if let Some(instead) = self.instead.get(&request.line) {
            return instead.clone();
        }
        let bearer = request.bearer.as_deref();
        match request.line.as_str() {
            "POST /api/oauth2/token" => self.token(&request.body),
            "POST /api/oauth2/token/revoke" => {
                let form: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                    .into_owned()
                    .collect();
                self.revoked.push(form["token"].clone());
                json(200, serde_json::json!({}))
            }
            "GET /api/users/@me" => self.user(
                bearer,
                json(
                    200,
                    serde_json::json!({
                        "id": USER_ID.to_string(), "username": "ada.static",
                        "global_name": "Ada", "avatar": AVATAR,
                    }),
                ),
            ),
            "GET /api/users/@me/relationships" => self.user(
                bearer,
                json(
                    200,
                    serde_json::json!([
                        { "id": "11", "type": 1, "user": { "id": "11", "username": "bix" } },
                        { "id": "12", "type": 1, "user": { "id": "12", "username": "cy" } },
                        { "id": "13", "type": 2, "user": { "id": "13", "username": "blocked" } },
                    ]),
                ),
            ),
            line if line == format!("GET /cdn/avatars/{USER_ID}/{AVATAR}.png") => {
                (200, "Content-Type: image/png\r\n".into(), PNG.to_vec())
            }
            "POST /v1/pass" => self.pass(request),
            "POST /v1/directory" => self.check_in(request),
            "POST /v1/directory/remove" => self.remove(request),
            _ => json(404, serde_json::json!({})),
        }
    }
}

impl Stub {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let record = Arc::new(Mutex::new(Record::default()));
        let shared = record.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let record = shared.clone();
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut stream).await else {
                        return;
                    };
                    let slow = {
                        let mut record = record.lock().unwrap();
                        record.requests.push(request.line.clone());
                        record
                            .bodies
                            .insert(request.line.clone(), request.body.clone());
                        record.slow.contains(&request.line)
                    };
                    if slow {
                        tokio::time::sleep(SLOW).await;
                    }
                    let (status, headers, body) = record.lock().unwrap().answer(&request);
                    let head = format!(
                        "HTTP/1.1 {status} Stub\r\nContent-Length: {}\r\n{headers}\
                         Connection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { base, record }
    }

    pub fn config(&self) -> Config {
        Config {
            api: format!("{}/api", self.base),
            cdn: format!("{}/cdn", self.base),
            pass_url: format!("{}/v1/pass", self.base),
            client_id: CLIENT_ID.into(),
            proxy: false,
        }
    }

    pub fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap()
    }

    /// A browser that, at its `n`th opening, goes back to the app with `queries[n]` and the
    /// state. Past the last, it does nothing, as a user who walked away.
    pub fn browser(&self, queries: &[&str]) -> impl FnMut(&str) -> Result<(), String> + use<> {
        let mut queries: VecDeque<String> = queries.iter().map(|q| (*q).to_owned()).collect();
        let stub = self.clone();
        move |address: &str| {
            let address = Url::parse(address).unwrap();
            assert_eq!(address.path(), "/oauth2/authorize");
            let q: HashMap<String, String> = address.query_pairs().into_owned().collect();
            assert_eq!(q["response_type"], "code");
            assert_eq!(q["client_id"], CLIENT_ID);
            assert_eq!(q["code_challenge_method"], "S256");
            {
                let mut record = stub.record();
                record.asked.push(q["scope"].clone());
                record.challenge = q["code_challenge"].clone();
                record.redirect_uri = q["redirect_uri"].clone();
                record.granted = q["scope"].clone();
            }
            let Some(query) = queries.pop_front() else {
                return Ok(());
            };
            let back = Url::parse(&q["redirect_uri"]).unwrap();
            assert_eq!(back.host_str(), Some("127.0.0.1"));
            assert_eq!(back.path(), "/callback");
            let request = format!(
                "GET /callback?{query}&state={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                q["state"]
            );
            let port = back.port().unwrap();
            tokio::spawn(async move {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut page = String::new();
                stream.read_to_string(&mut page).await.unwrap();
            });
            Ok(())
        }
    }
}
