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

/// Asks two well-known pages for an answer only they can give. The login page that some providers
/// put in front of everything when a subscription ends does not pass for the internet.
pub fn works() -> bool {
    any(vec![cloudflare, microsoft], LIMIT)
}

fn cloudflare() -> bool {
    let address = SocketAddr::from(([1, 1, 1, 1], 80));
    answers(address, "1.1.1.1", "/", "cloudflare")
}

fn microsoft() -> bool {
    static LOOKING: AtomicBool = AtomicBool::new(false);
    let host = "www.msftconnecttest.com";
    alone(&LOOKING, || (host, 80).to_socket_addrs().ok())
        .flatten()
        .and_then(|mut found| found.find(SocketAddr::is_ipv4))
        .is_some_and(|a| answers(a, host, "/connecttest.txt", "microsoft connect test"))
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
fn any(checks: Vec<fn() -> bool>, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    let (answer, wait) = channel();
    for check in checks {
        let answer = answer.clone();
        // If no thread can start, the check has not succeeded.
        let _ = Builder::new().name("web check".into()).spawn(move || {
            let _ = answer.send(check());
        });
    }
    drop(answer);
    std::iter::from_fn(|| {
        let left = end.saturating_duration_since(Instant::now());
        wait.recv_timeout(left).ok()
    })
    .any(|worked| worked)
}

/// Whether the start of the answer contains `proof`, ignoring case.
fn answers(address: SocketAddr, host: &str, path: &str, proof: &str) -> bool {
    let fetch = || -> std::io::Result<String> {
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
    fetch().is_ok_and(|answer| answer.contains(proof))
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

    #[test]
    fn the_real_page_counts() {
        let page = serve("HTTP/1.1 301 Moved Permanently\r\nServer: cloudflare\r\n\r\n");
        assert!(answers(page, "1.1.1.1", "/", "cloudflare"));
    }

    #[test]
    fn a_login_page_in_its_place_does_not() {
        let page = serve("HTTP/1.1 302 Found\r\nLocation: http://hotspot.local/login\r\n\r\n");
        assert!(!answers(page, "1.1.1.1", "/", "cloudflare"));
    }

    #[test]
    fn one_success_is_enough_and_a_check_that_hangs_holds_nobody_up() {
        let hangs = || {
            std::thread::sleep(Duration::from_secs(5));
            true
        };
        let limit = Duration::from_millis(200);
        let began = Instant::now();
        assert!(any(vec![|| false, hangs, || true], limit));
        assert!(!any(vec![|| false, hangs], limit));
        assert!(!any(vec![|| false, || false], Duration::from_secs(60)));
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
        assert!(!answers(address, "1.1.1.1", "/", "cloudflare"));
    }
}
