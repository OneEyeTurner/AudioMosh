//! The one request the browser brings back: a tiny HTTP server on 127.0.0.1 that lives for one
//! sign-in. It reads the request line and answers with a fixed page that repeats nothing of it.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use mosh_core::discord::{
    AuthCode, Callback, MAX_REQUEST_LINE, Refusal, State, parse_callback, redirect_uri,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// The longest a connection may take to send its request, and to take the answer. A browser
/// opens spare connections that never speak.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections served at once. More wait in the listener's queue.
const MAX_CONNECTIONS: usize = 16;
/// The most bytes taken and dropped of a request after its answer: far over any browser's cookies.
const MAX_DRAIN: u64 = 1024 * 1024;

/// What ends the wait.
#[derive(Debug)]
pub(super) enum Answer {
    Code(AuthCode),
    Refused(Refusal),
}

pub(super) struct Loopback {
    listener: TcpListener,
    port: u16,
}

impl Loopback {
    /// Listens on a free port of 127.0.0.1 and no other address.
    pub async fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    pub fn redirect_uri(&self) -> String {
        redirect_uri(self.port)
    }

    /// Serves connections, each on its own so a silent one holds up nobody, until one brings the
    /// redirect of the sign-in that holds `state`. The listener closes then, so a later
    /// connection is refused. Never returns otherwise: the caller bounds the wait.
    pub async fn wait(self, state: State) -> Answer {
        let state = Arc::new(state);
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = self.listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    match accepted {
                        Ok((stream, _)) => {
                            connections.spawn(serve(stream, state.clone()));
                        }
                        // Such as too many open files. Trying again at once would spin.
                        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                    }
                }
                Some(served) = connections.join_next() => {
                    if let Ok(Some(answer)) = served {
                        return answer;
                    }
                }
            }
        }
    }
}

/// The request as far as the end of its first line, or what arrived of a line too long to take.
async fn read_line(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut request = Vec::new();
    let mut chunk = [0; 1024];
    // One byte over the cap leaves room for the `\r`, so a line cut here is still refused.
    while request.len() <= MAX_REQUEST_LINE + 1 {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        request.extend_from_slice(&chunk[..n]);
        if chunk[..n].contains(&b'\n') {
            break;
        }
    }
    Some(request)
}

async fn respond(stream: &mut TcpStream, status: &str, text: &str) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html>\n<html lang=\"en\"><meta charset=\"utf-8\"><title>AudioMosh</title>\n\
         <body style=\"font-family: system-ui, sans-serif; text-align: center; margin-top: 20vh\">\n\
         <p>{text}</p>\n"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

const SIGNED_IN: &str = "You are signed in. You can close this tab and go back to AudioMosh.";
const NOT_SIGNED_IN: &str =
    "You are not signed in. You can close this tab and go back to AudioMosh.";
const NOT_FOUND: &str = "There is nothing here.";

async fn serve(mut stream: TcpStream, state: Arc<State>) -> Option<Answer> {
    let request = timeout(CONNECTION_TIMEOUT, read_line(&mut stream))
        .await
        .ok()??;
    let (status, text, answer) = match parse_callback(&request, &state) {
        Callback::Code(code) => ("200 OK", SIGNED_IN, Some(Answer::Code(code))),
        Callback::Refused(why) => ("200 OK", NOT_SIGNED_IN, Some(Answer::Refused(why))),
        Callback::NotFound => ("404 Not Found", NOT_FOUND, None),
        Callback::WrongState | Callback::BadRequest => ("400 Bad Request", NOT_SIGNED_IN, None),
    };
    let _ = timeout(CONNECTION_TIMEOUT, respond(&mut stream, status, text)).await;
    // Closing with bytes unread would reset the connection and lose the answer.
    let mut rest = stream.take(MAX_DRAIN);
    let _ = timeout(
        Duration::from_secs(1),
        tokio::io::copy(&mut rest, &mut tokio::io::sink()),
    )
    .await;
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Waiting {
        port: u16,
        state: State,
        answer: tokio::task::JoinHandle<Answer>,
    }

    async fn waiting() -> Waiting {
        let loopback = Loopback::bind().await.unwrap();
        let port = loopback.port;
        let state = State::new([7; 16]);
        let answer = tokio::spawn(loopback.wait(state.clone()));
        Waiting {
            port,
            state,
            answer,
        }
    }

    /// Sends `request` and gives back everything the server answered.
    async fn send(port: u16, request: &[u8]) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream.write_all(request).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    async fn get(port: u16, target: &str) -> String {
        send(
            port,
            format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes(),
        )
        .await
    }

    fn status(answer: &str) -> &str {
        answer.lines().next().unwrap_or_default()
    }

    #[tokio::test]
    async fn only_the_redirect_with_the_state_ends_the_wait_and_only_once() {
        let w = waiting().await;
        let state = w.state.as_str();
        for (target, want) in [
            ("/favicon.ico".to_owned(), "HTTP/1.1 404 Not Found"),
            (
                "/callback?code=stolen&state=nope".to_owned(),
                "HTTP/1.1 400 Bad Request",
            ),
            (
                "/callback?code=stolen".to_owned(),
                "HTTP/1.1 400 Bad Request",
            ),
            (
                format!("/callback?state={state}"),
                "HTTP/1.1 400 Bad Request",
            ),
        ] {
            assert_eq!(status(&get(w.port, &target).await), want, "{target}");
        }
        assert!(!w.answer.is_finished());
        let post = format!("POST /callback?code=abc&state={state} HTTP/1.1\r\n\r\n");
        assert_eq!(
            status(&send(w.port, post.as_bytes()).await),
            "HTTP/1.1 400 Bad Request"
        );

        let page = get(w.port, &format!("/callback?code=abc123&state={state}")).await;
        assert_eq!(status(&page), "HTTP/1.1 200 OK");
        for header in [
            "Content-Type: text/html; charset=utf-8",
            "Cache-Control: no-store",
            "Connection: close",
        ] {
            assert!(page.contains(header), "{header}: {page}");
        }
        assert!(page.contains("You are signed in."), "{page}");
        assert!(!page.contains("abc123") && !page.contains(state), "{page}");
        let Answer::Code(code) = w.answer.await.unwrap() else {
            panic!("a code");
        };
        assert_eq!(code.expose(), "abc123");
        let again = TcpStream::connect((Ipv4Addr::LOCALHOST, w.port)).await;
        assert_eq!(
            again.unwrap_err().kind(),
            std::io::ErrorKind::ConnectionRefused
        );
    }

    #[tokio::test]
    async fn a_refusal_ends_the_wait_with_a_page_that_says_so() {
        let w = waiting().await;
        let target = format!("/callback?error=access_denied&state={}", w.state.as_str());
        let page = get(w.port, &target).await;
        assert!(page.contains("You are not signed in."), "{page}");
        assert!(matches!(
            w.answer.await.unwrap(),
            Answer::Refused(Refusal::AccessDenied)
        ));
    }

    #[tokio::test]
    async fn a_request_line_over_the_cap_is_refused_and_the_wait_goes_on() {
        let w = waiting().await;
        let request = format!(
            "GET /callback?code=a&state={}&pad={} HTTP/1.1\r\n\r\n",
            w.state.as_str(),
            "x".repeat(MAX_REQUEST_LINE)
        );
        assert_eq!(
            status(&send(w.port, request.as_bytes()).await),
            "HTTP/1.1 400 Bad Request"
        );
        assert!(!w.answer.is_finished());
        w.answer.abort();
    }

    #[tokio::test]
    async fn a_browser_with_many_cookies_for_127_0_0_1_signs_in() {
        let w = waiting().await;
        let cookies = format!("Cookie: k={}\r\n", "c".repeat(4000)).repeat(17);
        assert!(cookies.len() > 64 * 1024);
        let line = format!(
            "GET /callback?code=abc&state={} HTTP/1.1\r\n",
            w.state.as_str()
        );
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, w.port))
            .await
            .unwrap();
        stream.write_all(line.as_bytes()).await.unwrap();
        // The answer is ready while the browser is still sending, which must not reset it.
        for part in [cookies.as_str(), "\r\n"] {
            tokio::time::sleep(Duration::from_millis(100)).await;
            stream.write_all(part.as_bytes()).await.unwrap();
        }
        let mut page = String::new();
        stream.read_to_string(&mut page).await.unwrap();
        drop(stream);
        assert_eq!(status(&page), "HTTP/1.1 200 OK");
        assert!(page.contains("You are signed in."), "{page}");
        assert!(matches!(w.answer.await.unwrap(), Answer::Code(_)));
    }

    #[tokio::test]
    async fn a_silent_connection_holds_up_nobody() {
        let w = waiting().await;
        let mut silent = Vec::new();
        for _ in 0..3 {
            silent.push(
                TcpStream::connect((Ipv4Addr::LOCALHOST, w.port))
                    .await
                    .unwrap(),
            );
        }
        let target = format!("/callback?code=abc&state={}", w.state.as_str());
        let page = timeout(Duration::from_secs(2), get(w.port, &target))
            .await
            .expect("answered before the silent connections time out");
        assert_eq!(status(&page), "HTTP/1.1 200 OK");
        assert!(matches!(w.answer.await.unwrap(), Answer::Code(_)));
    }

    #[tokio::test]
    async fn the_listener_is_on_loopback_only() {
        let loopback = Loopback::bind().await.unwrap();
        let addr = loopback.listener.local_addr().unwrap();
        assert_eq!(addr.ip(), std::net::IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(
            loopback.redirect_uri(),
            format!("http://127.0.0.1:{}/callback", addr.port())
        );
    }
}
