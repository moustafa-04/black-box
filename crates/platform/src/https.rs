//! Pages over HTTPS, by the means of Windows: its certificates, and its proxy if there is one.

use lagsight_core::update::{Reply, Request, Web};
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const PIECE: usize = 64 * 1024;
const TIMEOUT_MS: i32 = 15_000;
const HTTPS: u16 = 443;

#[derive(Debug, Clone, Copy, Default)]
pub struct Https;

/// Closes itself.
struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Handle, String> {
        match handle.is_null() {
            true => Err(last_error()),
            false => Ok(Handle(handle)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is open, and nobody uses it any more.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn last_error() -> String {
    // SAFETY: always allowed.
    let code = unsafe { GetLastError() };
    format!("Windows says {code}")
}

fn done(result: i32) -> Result<(), String> {
    match result {
        0 => Err(last_error()),
        _ => Ok(()),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Web for Https {
    fn get(
        &self,
        request: Request,
        so_far: &mut dyn FnMut(usize, Option<usize>),
    ) -> Result<Reply, String> {
        let address = request.url.strip_prefix("https://").ok_or("not https")?;
        let (host, path) = address.split_at(address.find('/').unwrap_or(address.len()));
        // SAFETY: all texts end with a zero and live until the calls return. The handles are open,
        // and close in the reverse order.
        let (_session, _connection, open) = unsafe {
            let session = Handle::new(WinHttpOpen(
                wide("Lagsight").as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            let t = TIMEOUT_MS;
            done(WinHttpSetTimeouts(session.0, t, t, t, t))?;
            let connection = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), HTTPS, 0))?;
            let open = Handle::new(WinHttpOpenRequest(
                connection.0,
                wide("GET").as_ptr(),
                wide(path).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            if !request.follow {
                let off = WINHTTP_DISABLE_REDIRECTS;
                let size = size_of::<u32>() as u32;
                let option = WINHTTP_OPTION_DISABLE_FEATURE;
                done(WinHttpSetOption(
                    open.0,
                    option,
                    (&raw const off).cast(),
                    size,
                ))?;
            }
            done(WinHttpSendRequest(open.0, null(), 0, null(), 0, 0, 0))?;
            done(WinHttpReceiveResponse(open.0, null_mut()))?;
            (session, connection, open)
        };
        let all = number(&open, WINHTTP_QUERY_CONTENT_LENGTH).map(|n| n as usize);
        let mut reply = Reply {
            status: number(&open, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0) as u16,
            location: location(&open),
            body: Vec::new(),
        };
        let mut piece = vec![0u8; PIECE];
        loop {
            let mut came = 0;
            // SAFETY: there is room for as much as it is told.
            done(unsafe {
                WinHttpReadData(open.0, piece.as_mut_ptr().cast(), PIECE as u32, &mut came)
            })?;
            if came == 0 {
                break;
            }
            reply.body.extend_from_slice(&piece[..came as usize]);
            if reply.body.len() > request.limit {
                return Err(format!("more than {} bytes", request.limit));
            }
            so_far(reply.body.len(), all);
        }
        match all {
            Some(all) if reply.body.len() != all => {
                Err(format!("only {} of {all} bytes", reply.body.len()))
            }
            _ => Ok(reply),
        }
    }

    fn sha256(&self, bytes: &[u8]) -> Option<String> {
        let mut sum = [0u8; 32];
        let size = u32::try_from(bytes.len()).ok()?;
        // SAFETY: both ends are as long as they are said to be.
        let status = unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                null(),
                0,
                bytes.as_ptr(),
                size,
                sum.as_mut_ptr(),
                sum.len() as u32,
            )
        };
        (status == 0).then(|| sum.iter().map(|b| format!("{b:02x}")).collect())
    }
}

fn number(open: &Handle, what: u32) -> Option<u32> {
    let mut number = 0u32;
    let mut size = size_of::<u32>() as u32;
    let what = what | WINHTTP_QUERY_FLAG_NUMBER;
    // SAFETY: the size is that of the number.
    let found = unsafe {
        let to = (&raw mut number).cast();
        WinHttpQueryHeaders(open.0, what, null(), to, &mut size, null_mut())
    };
    (found != 0).then_some(number)
}

fn location(open: &Handle) -> Option<String> {
    let mut text = [0u16; 2_048];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: the size is that of the text.
    let found = unsafe {
        let to = text.as_mut_ptr().cast();
        WinHttpQueryHeaders(
            open.0,
            WINHTTP_QUERY_LOCATION,
            null(),
            to,
            &mut size,
            null_mut(),
        )
    };
    (found != 0).then(|| String::from_utf16_lossy(&text[..size as usize / 2]))
}

/// Starts an installer that asks nothing, shows how far it is, and opens the app again.
pub fn install(installer: &std::path::Path) -> io::Result<()> {
    let mut command = std::process::Command::new(installer);
    command.args(["/P", "/R", "/UPDATE"]).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_are_right() {
        let sum = Https.sha256(b"abc").unwrap();
        assert_eq!(
            sum,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn only_https_is_spoken() {
        let request = Request {
            url: "http://github.com/",
            follow: true,
            limit: 10,
        };
        assert!(Https.get(request, &mut |_, _| {}).is_err());
    }

    /// Asks the real server. This machine has to be in the internet, as those of GitHub are.
    #[test]
    fn the_published_version_is_found() {
        let newest = lagsight_core::update::newest(&Https).unwrap();
        println!("the newest version is {newest}");
        let mut heard = 0;
        let got = lagsight_core::update::download(&Https, newest, &mut |percent| heard = percent);
        let installer = got.unwrap();
        println!("{} bytes", installer.len());
        assert_eq!(heard, 100);
        assert!(installer.starts_with(b"MZ"));
    }
}
