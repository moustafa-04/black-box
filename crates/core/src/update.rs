//! Finds out whether there is a newer version, and gets it. It comes from the page where everybody
//! gets it, and nothing is said there about who asks. Installing it is up to the shell.

use serde::Serialize;
use std::fmt;

/// Where the versions are published. Nothing else is ever trusted with one.
pub const SITE: &str = "https://github.com/moustafa-04/lagsight";
const HOST: &str = "https://github.com";
const FOLDER: &str = "/moustafa-04/lagsight";

const SUMS: &str = "SHA256SUMS.txt";
/// Far more than any of them has.
const LARGEST_LIST: usize = 64 * 1024;
const LARGEST_INSTALLER: usize = 120 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// The one that runs.
    pub fn mine() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("every version has three numbers")
    }

    /// Three numbers and nothing else, because it becomes a part of addresses and of file names.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| {
            let plain = (1..=5).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| part.parse().ok()).flatten()
        });
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Version(version))
    }

    pub fn installer(self) -> String {
        format!("Lagsight_{self}_x64-setup.exe")
    }

    /// The page that tells what is new in it.
    pub fn page(self) -> String {
        format!("{SITE}/releases/tag/v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// What a server has said.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub status: u16,
    /// Where to look instead.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub url: &'a str,
    /// Goes on to where the server points.
    pub follow: bool,
    /// Fails if there is more than this.
    pub limit: usize,
}

/// What this needs from Windows.
pub trait Web {
    /// Gets a page over a connection whose other end has proved who it is. `so_far` hears how many
    /// bytes have come, and of how many if that is known.
    fn get(
        &self,
        request: Request,
        so_far: &mut dyn FnMut(usize, Option<usize>),
    ) -> Result<Reply, String>;

    /// The SHA-256 of these bytes, in small letters.
    fn sha256(&self, bytes: &[u8]) -> Option<String>;
}

/// Why there is no new version now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// The server cannot be reached, or does not have it.
    NoAnswer,
    /// What came is not what was published.
    Damaged,
    /// It cannot be stored or started here.
    Refused,
}

/// The version that was published last.
pub fn newest(web: &impl Web) -> Result<Version, String> {
    let request = Request {
        url: &format!("{SITE}/releases/latest"),
        follow: false,
        limit: LARGEST_LIST,
    };
    let reply = web.get(request, &mut |_, _| {})?;
    let location = reply.location.unwrap_or_default();
    let tag = location
        .strip_prefix(HOST)
        .unwrap_or(&location)
        .strip_prefix(FOLDER)
        .and_then(|rest| rest.strip_prefix("/releases/tag/v"));
    tag.and_then(Version::parse)
        .ok_or_else(|| format!("status {} and {location:?}", reply.status))
}

/// Gets the installer of a version, and makes sure that it is the published one. `so_far` hears the
/// percentage.
pub fn download(
    web: &impl Web,
    version: Version,
    so_far: &mut dyn FnMut(u8),
) -> Result<Vec<u8>, (Trouble, String)> {
    let name = version.installer();
    let get = |file: &str, limit, so_far: &mut dyn FnMut(usize, Option<usize>)| {
        let request = Request {
            url: &format!("{SITE}/releases/download/v{version}/{file}"),
            follow: true,
            limit,
        };
        match web.get(request, so_far) {
            Ok(reply) if reply.status == 200 => Ok(reply.body),
            Ok(reply) => Err((
                Trouble::NoAnswer,
                format!("{file}: status {}", reply.status),
            )),
            Err(error) => Err((Trouble::NoAnswer, format!("{file}: {error}"))),
        }
    };
    let sums = get(SUMS, LARGEST_LIST, &mut |_, _| {})?;
    let wanted = sum_of(&String::from_utf8_lossy(&sums), &name)
        .ok_or_else(|| (Trouble::Damaged, format!("{SUMS} does not know {name}")))?;
    let installer = get(&name, LARGEST_INSTALLER, &mut |came, all| {
        if let Some(all) = all.filter(|all| *all > 0) {
            so_far((came * 100 / all).min(100) as u8);
        }
    })?;
    match web.sha256(&installer) {
        Some(sum) if sum == wanted => Ok(installer),
        sum => {
            let bytes = installer.len();
            let why = format!("{bytes} bytes with the sum {sum:?} instead of {wanted}");
            Err((Trouble::Damaged, why))
        }
    }
}

/// The sum of a file in a list as `sha256sum` writes it.
fn sum_of(list: &str, file: &str) -> Option<String> {
    let mut lines = list.lines().filter_map(|line| line.split_once(' '));
    let (sum, _) =
        lines.find(|(_, name)| name.trim_start_matches([' ', '*']).trim_end() == file)?;
    let whole = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
    whole.then(|| sum.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Its sums are the lengths, in 64 digits.
    #[derive(Default)]
    struct Pretend(HashMap<String, Reply>);

    impl Pretend {
        fn with(mut self, path: &str, status: u16, location: Option<&str>, body: &str) -> Self {
            let reply = Reply {
                status,
                location: location.map(Into::into),
                body: body.into(),
            };
            self.0.insert(format!("{SITE}/releases/{path}"), reply);
            self
        }
    }

    impl Web for Pretend {
        fn get(
            &self,
            request: Request,
            so_far: &mut dyn FnMut(usize, Option<usize>),
        ) -> Result<Reply, String> {
            let reply = self.0.get(request.url).cloned().ok_or("no answer")?;
            assert!(reply.body.len() <= request.limit);
            let all = reply.body.len();
            so_far(all / 2, Some(all));
            so_far(all, Some(all));
            Ok(reply)
        }

        fn sha256(&self, bytes: &[u8]) -> Option<String> {
            Some(format!("{:064}", bytes.len()))
        }
    }

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_are_three_numbers_in_order() {
        assert!(version("0.10.0") > version("0.9.12"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert_eq!(version("0.12.0").to_string(), "0.12.0");
        assert!(Version::mine() > version("0.0.1"));
        for text in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3-beta",
            "+1.2.3",
            "1..3",
            "1.2.3/..",
            "1.2.999999",
        ] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_newest_version_is_where_the_page_points() {
        let points = |to| newest(&Pretend::default().with("latest", 302, Some(to), ""));
        let whole = format!("{SITE}/releases/tag/v0.13.1");
        assert_eq!(points(&whole), Ok(version("0.13.1")));
        assert_eq!(
            points("/moustafa-04/lagsight/releases/tag/v0.13.1"),
            Ok(version("0.13.1"))
        );
        for elsewhere in [
            "https://hotel.example/login",
            "https://github.com/someone/lagsight/releases/tag/v9.0.0",
            "https://github.com.example/moustafa-04/lagsight/releases/tag/v9.0.0",
            "https://github.com/moustafa-04/lagsight/releases",
            "https://github.com/moustafa-04/lagsight/releases/tag/v9.0.0?x=1",
        ] {
            assert!(points(elsewhere).is_err(), "{elsewhere}");
        }
        assert!(newest(&Pretend::default()).is_err());
        assert!(newest(&Pretend::default().with("latest", 200, None, "<html>")).is_err());
    }

    #[test]
    fn only_the_published_installer_is_taken() {
        let file = "Lagsight_0.13.0_x64-setup.exe";
        let at = |name: &str| format!("download/v0.13.0/{name}");
        let get = |list: &str, status, installer: &str| {
            let web = Pretend::default().with(&at(SUMS), 200, None, list).with(
                &at(file),
                status,
                None,
                installer,
            );
            let mut heard = Vec::new();
            let got = download(&web, version("0.13.0"), &mut |percent| heard.push(percent));
            (got.map_err(|(trouble, _)| trouble), heard)
        };
        let list = format!("{:064}  {file}\n", 8);
        assert_eq!(
            get(&list, 200, "the file"),
            (Ok(b"the file".to_vec()), vec![50, 100])
        );
        assert_eq!(get(&list, 200, "another file").0, Err(Trouble::Damaged));
        assert_eq!(get(&list, 404, "the file").0, Err(Trouble::NoAnswer));
        assert_eq!(get("", 200, "the file").0, Err(Trouble::Damaged));
        assert_eq!(
            get(&format!("8  {file}"), 200, "the file").0,
            Err(Trouble::Damaged)
        );
        let other = format!("{:064}  Other_{file}\n", 8);
        assert_eq!(get(&other, 200, "the file").0, Err(Trouble::Damaged));
        let nothing = download(&Pretend::default(), version("0.13.0"), &mut |_| {});
        assert_eq!(nothing.unwrap_err().0, Trouble::NoAnswer);
    }

    #[test]
    fn sums_are_read_as_they_are_published() {
        let sum = "A1CB791239E38767A2F4A714A1184DF891559062F63DE4B76D11E7C0DE43E364";
        for line in [format!("{sum}  a.exe"), format!("{sum} *a.exe\r")] {
            let list = format!("{:064}  b.exe\n{line}\n", 1);
            assert_eq!(sum_of(&list, "a.exe"), Some(sum.to_lowercase()), "{line}");
        }
    }
}
