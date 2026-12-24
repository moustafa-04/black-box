//! A second opinion for outages: does the web still work when pings do not?

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(2_500);

/// Asks two well-known pages for an answer only they can give. The login page that some providers
/// put in front of everything when a subscription ends does not pass for the internet.
pub fn works() -> bool {
    let cloudflare = SocketAddr::from(([1, 1, 1, 1], 80));
    if answers(cloudflare, "1.1.1.1", "/", "cloudflare") {
        return true;
    }
    let microsoft = "www.msftconnecttest.com";
    (microsoft, 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut found| found.find(SocketAddr::is_ipv4))
        .is_some_and(|a| answers(a, microsoft, "/connecttest.txt", "microsoft connect test"))
}

/// Whether the start of the answer contains `proof`, ignoring case.
fn answers(address: SocketAddr, host: &str, path: &str, proof: &str) -> bool {
    let fetch = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )?;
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
    fn a_closed_port_does_not() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        assert!(!answers(address, "1.1.1.1", "/", "cloudflare"));
    }
}
