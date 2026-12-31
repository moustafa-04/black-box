//! A second opinion for outages: does the web still work when pings do not?

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::Builder;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(2_500);
/// Looking up a name on a dead line can take much longer than this.
const LIMIT: Duration = Duration::from_secs(4);

/// What came back from the web, from the worst to the best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Answer {
    Nothing,
    /// Somebody else answers in place of the page: the login page of a hotel or a café, or the one
    /// that some providers put in front of everything when a subscription ends.
    SignIn,
    Works,
}

/// Asks two well-known pages for an answer only they can give.
pub fn ask() -> Answer {
    best(vec![cloudflare, microsoft], LIMIT)
}

fn cloudflare() -> Answer {
    let address = SocketAddr::from(([1, 1, 1, 1], 80));
    fetch(address, "1.1.1.1", "/", |page| {
        page.header("server") == Some("cloudflare")
    })
}

fn microsoft() -> Answer {
    static LOOKING: AtomicBool = AtomicBool::new(false);
    let host = "www.msftconnecttest.com";
    alone(&LOOKING, || (host, 80).to_socket_addrs().ok())
        .flatten()
        .and_then(|mut found| found.find(SocketAddr::is_ipv4))
        .map_or(Answer::Nothing, |a| {
            fetch(a, host, "/connecttest.txt", |page| {
                page.status == 200 && page.body.trim() == "microsoft connect test"
            })
        })
}

/// Does this unless it is still being done from before. Nothing can stop a lookup that hangs, so on a
/// line that is dead for hours, more and more threads would wait for one.
fn alone<T>(busy: &AtomicBool, what: impl FnOnce() -> T) -> Option<T> {
    if busy.swap(true, Ordering::AcqRel) {
        return None;
    }
    let done = what();
    busy.store(false, Ordering::Release);
    Some(done)
}

/// Runs all checks at the same time, until one succeeds, all have failed or the time is up.
fn best(checks: Vec<fn() -> Answer>, limit: Duration) -> Answer {
    let end = Instant::now() + limit;
    let (sender, wait) = channel();
    for check in checks {
        let sender = sender.clone();
        // If no thread can start, the check has not succeeded.
        let _ = Builder::new().name("web check".into()).spawn(move || {
            let _ = sender.send(check());
        });
    }
    drop(sender);
    let mut best = Answer::Nothing;
    while best != Answer::Works {
        let left = end.saturating_duration_since(Instant::now());
        match wait.recv_timeout(left) {
            Ok(answer) => best = best.max(answer),
            Err(_) => break,
        }
    }
    best
}

/// The beginning of an answer, in small letters.
struct Page<'a> {
    status: u16,
    head: &'a str,
    body: &'a str,
}

impl<'a> Page<'a> {
    fn read(answer: &'a str) -> Option<Page<'a>> {
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((answer, ""));
        let (first, head) = head.split_once("\r\n").unwrap_or((head, ""));
        let mut words = first.split_ascii_whitespace();
        words.next().filter(|word| word.starts_with("http/"))?;
        let status = words.next()?.parse().ok()?;
        Some(Page { status, head, body })
    }

    fn header(&self, name: &str) -> Option<&'a str> {
        let mut headers = self.head.lines().filter_map(|line| line.split_once(':'));
        headers.find(|h| h.0 == name).map(|h| h.1.trim())
    }

    /// A page that wants something from the user. A proxy that only refuses is something else.
    fn asks_to_sign_in(&self) -> bool {
        match self.status {
            // This is what 511 was made for, though hardly anybody uses it.
            511 => true,
            301 | 302 | 303 | 307 | 308 => self.header("location").is_some(),
            200 => self.body.contains("<html") || self.body.contains("<!doctype html"),
            _ => false,
        }
    }
}

/// Whether the page there is the real one.
fn fetch(address: SocketAddr, host: &str, path: &str, is_real: fn(&Page) -> bool) -> Answer {
    let answer = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        // In one piece: a server that answers the first piece at once would close on the rest.
        let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes())?;
        let mut answer = Vec::new();
        // An error after the first bytes does not matter; they are enough.
        let _ = stream.take(4_096).read_to_end(&mut answer);
        Ok(String::from_utf8_lossy(&answer).to_ascii_lowercase())
    };
    let answer = answer().unwrap_or_default();
    match Page::read(&answer) {
        Some(page) if is_real(&page) => Answer::Works,
        Some(page) if page.asks_to_sign_in() => Answer::SignIn,
        _ => Answer::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve(answer: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 512];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(answer.as_bytes());
        });
        address
    }

    fn at_cloudflare(answer: &'static str) -> Answer {
        fetch(serve(answer), "1.1.1.1", "/", |page| {
            page.header("server") == Some("cloudflare")
        })
    }

    #[test]
    fn the_real_page_counts() {
        let page = "HTTP/1.1 301 Moved Permanently\r\nLocation: https://1.1.1.1/\r\nServer: cloudflare\r\n\r\n";
        assert_eq!(at_cloudflare(page), Answer::Works);
    }

    #[test]
    fn a_login_page_in_its_place_is_told_apart() {
        for page in [
            "HTTP/1.1 302 Found\r\nLocation: http://hotspot.local/login\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<!DOCTYPE html><title>Welcome</title>",
            "HTTP/1.0 511 Network Authentication Required\r\n\r\n",
            // Its text may well mention the name.
            "HTTP/1.1 200 OK\r\n\r\n<html>Protected by Cloudflare</html>",
        ] {
            assert_eq!(at_cloudflare(page), Answer::SignIn, "{page}");
        }
    }

    #[test]
    fn whoever_only_refuses_is_no_login_page() {
        for page in [
            "HTTP/1.1 403 Forbidden\r\n\r\n<html>cloudflare</html>",
            "HTTP/1.1 502 Bad Gateway\r\n\r\n",
            "HTTP/1.1 200 OK\r\n\r\nok",
            "SSH-2.0-dropbear\r\n",
            "",
        ] {
            assert_eq!(at_cloudflare(page), Answer::Nothing, "{page}");
        }
    }

    #[test]
    fn one_success_is_enough_and_a_check_that_hangs_holds_nobody_up() {
        let hangs = || {
            std::thread::sleep(Duration::from_secs(5));
            Answer::Works
        };
        let (nothing, sign_in, works) = (|| Answer::Nothing, || Answer::SignIn, || Answer::Works);
        let limit = Duration::from_millis(200);
        let began = Instant::now();
        assert_eq!(best(vec![nothing, hangs, works], limit), Answer::Works);
        assert_eq!(best(vec![sign_in, works], limit), Answer::Works);
        assert_eq!(best(vec![nothing, hangs], limit), Answer::Nothing);
        assert_eq!(best(vec![sign_in, hangs], limit), Answer::SignIn);
        let long = Duration::from_secs(60);
        assert_eq!(best(vec![nothing, sign_in, nothing], long), Answer::SignIn);
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn lookups_that_hang_do_not_pile_up() {
        let busy = AtomicBool::new(false);
        let second = alone(&busy, || alone(&busy, || "the second one"));
        assert_eq!(second, Some(None));
        assert_eq!(alone(&busy, || "the next one"), Some("the next one"));
    }

    #[test]
    fn a_closed_port_does_not() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        assert_eq!(fetch(address, "1.1.1.1", "/", |_| true), Answer::Nothing);
    }
}
