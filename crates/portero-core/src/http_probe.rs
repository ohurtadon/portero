//! Bounded HTTP metadata probes for local development listeners.

use std::io::Read;
use std::time::{Duration, Instant};

use scraper::Html;
use ureq::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, LOCATION};
use ureq::http::{Response, StatusCode};
use ureq::{Agent, Body};
use url::Url;

const TIMEOUT: Duration = Duration::from_millis(1_500);
const MAX_REDIRECTS: usize = 3;
const MAX_BODY_BYTES: u64 = 64 * 1024;

/// Metadata from a listener that answered over HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpProbeResult {
    /// Status code of the last HTTP response received.
    pub status: u16,
    /// Untrusted text extracted from the HTML title, when present.
    pub title: Option<String>,
    /// Same-origin favicon URL declared in the HTML, when present. The image is not fetched.
    pub favicon_url: Option<String>,
}

/// Supplies HTTP metadata for a local development port. Callers choose which ports to probe.
pub trait HttpProbe {
    /// Probes the port and returns `None` if no valid HTTP response is received.
    fn probe(&self, port: u16) -> Option<HttpProbeResult>;
}

/// A blocking probe restricted to plain HTTP on `127.0.0.1`.
pub struct LoopbackHttpProbe {
    agent: Agent,
}

impl Default for LoopbackHttpProbe {
    fn default() -> Self {
        let agent = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            // A later scan must connect to whoever holds the port at that time.
            .max_idle_connections(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent }
    }
}

impl HttpProbe for LoopbackHttpProbe {
    fn probe(&self, port: u16) -> Option<HttpProbeResult> {
        self.probe_with_timeout(port, TIMEOUT)
    }
}

impl LoopbackHttpProbe {
    fn probe_with_timeout(&self, port: u16, timeout: Duration) -> Option<HttpProbeResult> {
        if port == 0 {
            return None;
        }
        let mut url = Url::parse(&format!("http://127.0.0.1:{port}/")).ok()?;
        let started = Instant::now();
        let mut last_response = None;
        for redirects in 0..=MAX_REDIRECTS {
            let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
                break;
            };
            let Ok(response) = self
                .agent
                .get(url.as_str())
                .header(ACCEPT_ENCODING, "identity")
                .config()
                .timeout_global(Some(remaining))
                .build()
                .call()
            else {
                break;
            };
            if redirects < MAX_REDIRECTS
                && let Some(target) = redirect_target(&url, &response)
            {
                last_response = Some(status_only(response.status()));
                url = target;
            } else {
                return Some(read_response(response, &url));
            }
        }
        last_response
    }
}

fn status_only(status: StatusCode) -> HttpProbeResult {
    HttpProbeResult {
        status: status.as_u16(),
        title: None,
        favicon_url: None,
    }
}

fn redirect_target(current: &Url, response: &Response<Body>) -> Option<Url> {
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = response.headers().get(LOCATION)?.to_str().ok()?;
    let mut target = same_origin_url(current, current, location)?;
    target.set_fragment(None);
    (&target != current).then_some(target)
}

fn same_origin_url(origin: &Url, base: &Url, href: &str) -> Option<Url> {
    if href.trim().is_empty() {
        return None;
    }
    let target = base.join(href).ok()?;
    if target.scheme() != "http"
        || target.host() != origin.host()
        || target.port_or_known_default() != origin.port_or_known_default()
        || !target.username().is_empty()
        || target.password().is_some()
    {
        return None;
    }
    Some(target)
}

fn read_response(mut response: Response<Body>, url: &Url) -> HttpProbeResult {
    let mut result = status_only(response.status());
    let headers = response.headers();
    let html = headers.get(CONTENT_TYPE).is_none_or(|content_type| {
        content_type.to_str().is_ok_and(|value| {
            let mime = value.split(';').next().unwrap_or_default().trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
    });
    let identity = headers.get(CONTENT_ENCODING).is_none_or(|encoding| {
        encoding
            .to_str()
            .is_ok_and(|value| value.trim().eq_ignore_ascii_case("identity"))
    });
    if html && identity {
        let mut prefix = Vec::new();
        // Retain bytes already received when the body is interrupted or times out.
        let _ = response
            .body_mut()
            .as_reader()
            .take(MAX_BODY_BYTES)
            .read_to_end(&mut prefix);
        read_page_metadata(&String::from_utf8_lossy(&prefix), url, &mut result);
    }
    result
}

fn read_page_metadata(html: &str, url: &Url, result: &mut HttpProbeResult) {
    let document = Html::parse_document(html);
    let Some(head) = document
        .root_element()
        .child_elements()
        .find(|element| element.value().name() == "head")
    else {
        return;
    };

    if let Some(title) = head
        .child_elements()
        .find(|element| element.value().name() == "title")
    {
        let text: String = title.text().collect();
        let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        result.title = (!text.is_empty()).then_some(text);
    }

    let base = head
        .child_elements()
        .filter(|element| element.value().name() == "base")
        .find_map(|element| element.attr("href"))
        .and_then(|href| url.join(href).ok());
    result.favicon_url = head
        .child_elements()
        .filter(|element| element.value().name() == "link")
        .filter(|element| {
            element.attr("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("icon"))
            })
        })
        .filter_map(|element| element.attr("href"))
        .find_map(|href| same_origin_url(url, base.as_ref().unwrap_or(url), href))
        .map(String::from);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};

    fn listener() -> TcpListener {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
    }

    fn request(listener: &TcpListener, path: &str) -> TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "no request for {path}");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("cannot accept request for {path}: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(TIMEOUT)).unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                return stream;
            }
        }
    }

    fn serve(responses: Vec<(&'static str, String)>) -> (u16, JoinHandle<()>) {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        (port, serve_on(listener, responses))
    }

    fn serve_on(listener: TcpListener, responses: Vec<(&'static str, String)>) -> JoinHandle<()> {
        thread::spawn(move || {
            for (path, response) in responses {
                request(&listener, path)
                    .write_all(response.as_bytes())
                    .unwrap();
            }
        })
    }

    fn html_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn gets_the_status_title_and_declared_local_favicon() {
        let body = "<!doctype html><head><!-- <title>Ignore</title> -->\
                    <TITLE>  My app &amp; docs\n </TITLE>\
                    <link rel='shortcut Icon' href='/assets/icon.svg#dark'></head>";
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let server = serve_on(
            listener.try_clone().unwrap(),
            vec![("/", html_response("404 Not Found", body))],
        );

        assert_eq!(
            LoopbackHttpProbe::default().probe(port),
            Some(HttpProbeResult {
                status: 404,
                title: Some("My app & docs".into()),
                favicon_url: Some(format!("http://127.0.0.1:{port}/assets/icon.svg#dark")),
            })
        );
        server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn decodes_chunked_responses_before_extracting_the_title() {
        let response = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
                        7\r\n<title>\r\n\
                        C\r\nDocs</title>\r\n0\r\n\r\n";
        let (port, server) = serve(vec![("/", response.into())]);

        let result = LoopbackHttpProbe::default().probe(port).unwrap();
        assert_eq!(result.title.as_deref(), Some("Docs"));
        server.join().unwrap();
    }

    #[test]
    fn ignores_a_title_and_favicon_beyond_the_first_64_kib() {
        let body = " ".repeat(64 * 1024) + "<title>Too late</title><link rel=icon href=/late.ico>";
        let (port, server) = serve(vec![("/", html_response("200 OK", &body))]);

        assert_eq!(
            LoopbackHttpProbe::default().probe(port),
            Some(status_only(StatusCode::OK))
        );
        server.join().unwrap();
    }

    #[test]
    fn keeps_status_without_parsing_non_html() {
        let body = "<title>Not HTML</title>";
        let response = html_response("200 OK", body).replace("text/html", "text/plain");
        let (port, server) = serve(vec![("/", response)]);

        assert_eq!(
            LoopbackHttpProbe::default().probe(port),
            Some(status_only(StatusCode::OK))
        );
        server.join().unwrap();
    }

    #[test]
    fn follows_same_origin_redirects_and_resolves_icon_from_the_final_page() {
        let redirect = "HTTP/1.1 302 Found\r\nLocation: /docs/home#intro\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let (port, server) = serve(vec![
            ("/", redirect.into()),
            (
                "/docs/home",
                html_response("200 OK", "<title>Docs</title><link rel=icon href=icon.svg>"),
            ),
        ]);

        let result = LoopbackHttpProbe::default().probe(port).unwrap();
        assert_eq!(result.status, 200);
        assert_eq!(result.title.as_deref(), Some("Docs"));
        assert_eq!(
            result.favicon_url,
            Some(format!("http://127.0.0.1:{port}/docs/icon.svg"))
        );
        server.join().unwrap();
    }

    #[test]
    fn does_not_connect_to_a_redirect_target_on_a_different_port() {
        let target = listener();
        target.set_nonblocking(true).unwrap();
        let other_port = target.local_addr().unwrap().port();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{other_port}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let (port, server) = serve(vec![("/", redirect)]);

        assert_eq!(
            LoopbackHttpProbe::default().probe(port),
            Some(status_only(StatusCode::FOUND))
        );
        assert_eq!(target.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        server.join().unwrap();
    }

    #[test]
    fn accepts_only_plain_http_on_the_original_host_and_port() {
        let url = Url::parse("http://127.0.0.1:8080/").unwrap();
        for href in [
            "//localhost:8080/docs",
            "//127.0.0.2:8080/docs",
            "//example.test/docs",
            "https://127.0.0.1:8080/docs",
            "http://user@127.0.0.1:8080/docs",
            "http://127.0.0.1/docs",
        ] {
            assert_eq!(same_origin_url(&url, &url, href), None, "{href}");
        }
    }

    #[test]
    fn does_not_return_an_external_favicon_through_a_base_url() {
        let url = Url::parse("http://127.0.0.1:8080/").unwrap();
        let mut result = status_only(StatusCode::OK);

        read_page_metadata(
            "<base href='https://example.test/'><link rel=icon href=logo.svg>",
            &url,
            &mut result,
        );
        assert_eq!(result.favicon_url, None);
    }

    #[test]
    fn stops_following_redirects_at_the_limit() {
        let responses = ["/", "/one", "/two", "/three", "/four"]
            .windows(2)
            .map(|paths| {
                (paths[0], format!("HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", paths[1]))
            })
            .collect();
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let server = serve_on(listener.try_clone().unwrap(), responses);

        assert_eq!(
            LoopbackHttpProbe::default().probe(port),
            Some(status_only(StatusCode::FOUND))
        );
        server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn redirects_share_the_original_deadline() {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let mut first = request(&listener, "/");
            thread::sleep(Duration::from_millis(400));
            first.write_all(b"HTTP/1.1 302 Found\r\nLocation: /slow\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            drop(first);

            let mut second = request(&listener, "/slow");
            thread::sleep(Duration::from_millis(650));
            let _ = second.write_all(html_response("200 OK", "<title>Too late</title>").as_bytes());
        });

        let result =
            LoopbackHttpProbe::default().probe_with_timeout(port, Duration::from_millis(900));
        assert_eq!(result, Some(status_only(StatusCode::FOUND)));
        server.join().unwrap();
    }

    #[test]
    fn times_out_when_a_listener_never_returns_headers() {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (release, wait) = mpsc::channel::<()>();
        let server = thread::spawn(move || {
            let _stream = request(&listener, "/");
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
        });

        let start = Instant::now();
        let result =
            LoopbackHttpProbe::default().probe_with_timeout(port, Duration::from_millis(250));
        release.send(()).unwrap();
        assert_eq!(result, None);
        assert!(start.elapsed() < TIMEOUT);
        server.join().unwrap();
    }

    #[test]
    fn keeps_status_and_received_metadata_when_the_body_stalls() {
        let listener = listener();
        let port = listener.local_addr().unwrap().port();
        let (release, wait) = mpsc::channel::<()>();
        let server = thread::spawn(move || {
            let mut stream = request(&listener, "/");
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n<title>Already received</title>").unwrap();
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
        });

        let result =
            LoopbackHttpProbe::default().probe_with_timeout(port, Duration::from_millis(250));
        release.send(()).unwrap();
        let result = result.unwrap();
        assert_eq!(result.status, 200);
        assert_eq!(result.title.as_deref(), Some("Already received"));
        server.join().unwrap();
    }
}
