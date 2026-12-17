//! The download: a fixed list of places, HTTPS only, a size cap, timeouts.
//!
//! Every address is checked against [`ALLOWED`] before it is asked for,
//! redirects included: the client follows none on its own, and a redirect is
//! followed here only when its target passes the same check. Bodies are read
//! up to what is left of the family's 20 MB and no further. Nothing fetched is
//! ever run; what comes back is read as a font (see [`crate::face`]) or
//! refused.

use std::time::Duration;

use crate::catalogue::{FAMILY_LIMIT_BYTES, Family};
use crate::face::{FontFile, safe_file_name};

/// The hosts a download may reach, and the path every address on each has to
/// start with. raw.githubusercontent.com serves the google/fonts repository's
/// files as they are, at a pinned commit.
pub const ALLOWED: [(&str, &str); 1] = [("raw.githubusercontent.com", "/google/fonts/")];

/// How many redirects are followed, each one checked, before giving up.
const MAX_REDIRECTS: usize = 3;

/// The family's file list is text, a few KB.
const METADATA_LIMIT: u64 = 256 * 1024;

/// Whether an address may be fetched, and if not, why.
pub fn allowed(url: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{url} was not fetched: {why}."));
    let Some(rest) = url.strip_prefix("https://") else {
        return refuse("only HTTPS addresses are fetched");
    };
    let Some(slash) = rest.find('/') else {
        return refuse("it has no path");
    };
    let (authority, path) = rest.split_at(slash);
    if authority.is_empty() || authority.contains(['@', ':']) {
        return refuse("it carries a user name or a port");
    }
    let host = authority.to_ascii_lowercase();
    let Some((_, prefix)) = ALLOWED.iter().find(|(allowed, _)| *allowed == host) else {
        return refuse("that host is not one fonts are downloaded from");
    };
    if !path.starts_with(prefix) {
        return refuse("that path is not one fonts are downloaded from");
    }
    let lower = path.to_ascii_lowercase();
    let sneaky = path.contains(['?', '#', '\\'])
        || path.chars().any(|c| c.is_control() || c.is_whitespace())
        || path.contains("//")
        || path.split('/').any(|segment| segment == ".." || segment == ".")
        || ["%2e", "%2f", "%5c", "%00"].iter().any(|encoded| lower.contains(encoded));
    if sneaky {
        return refuse("its path is not a plain file path");
    }
    Ok(())
}

/// Where a redirect from `from` to `location` leads, if it may be followed:
/// an absolute HTTPS address or a path on the same host, either of which
/// then has to pass [`allowed`].
pub fn redirect_target(from: &str, location: &str) -> Result<String, String> {
    let location = location.trim();
    let target = if location.starts_with("https://") {
        location.to_string()
    } else if location.starts_with('/') && !location.starts_with("//") {
        let host = from
            .strip_prefix("https://")
            .and_then(|rest| rest.split('/').next())
            .ok_or_else(|| format!("{from} is not an HTTPS address"))?;
        format!("https://{host}{location}")
    } else {
        return Err(format!("A redirect to {location:?} was not followed: it is not an HTTPS address."));
    };
    allowed(&target).map_err(|why| format!("A redirect was not followed. {why}"))?;
    Ok(target)
}

/// One answer from a server.
pub struct Reply {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Something that can make a GET request. The real one is [`Https`]; tests
/// hand in their own, so nothing in them touches the network.
pub trait Transport {
    /// Fetch one address, reading at most `limit` bytes of body. Redirects
    /// are returned, not followed.
    fn get(&self, url: &str, limit: u64) -> Result<Reply, String>;
}

/// HTTPS through ureq, with rustls, redirects off and timeouts on.
pub struct Https {
    agent: ureq::Agent,
}

impl Default for Https {
    fn default() -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build();
        Https { agent: ureq::Agent::new_with_config(config) }
    }
}

impl Transport for Https {
    fn get(&self, url: &str, limit: u64) -> Result<Reply, String> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|why| format!("Could not reach the font server: {why}"))?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = if status == 200 {
            response
                .body_mut()
                .with_config()
                .limit(limit)
                .read_to_vec()
                .map_err(|why| match why {
                    ureq::Error::BodyExceedsLimit(_) => {
                        format!("The download is larger than the {} MB allowed.", FAMILY_LIMIT_BYTES >> 20)
                    }
                    other => format!("The download did not finish: {other}"),
                })?
        } else {
            Vec::new()
        };
        Ok(Reply { status, location, body })
    }
}

/// Fetch one address through `transport`, checked, following checked
/// redirects, and refusing a body over `limit`.
pub fn get(transport: &dyn Transport, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    allowed(url)?;
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let reply = transport.get(&url, limit)?;
        match reply.status {
            200 => {
                if reply.body.len() as u64 > limit {
                    return Err(format!("The download is larger than the {} MB allowed.", FAMILY_LIMIT_BYTES >> 20));
                }
                return Ok(reply.body);
            }
            301 | 302 | 303 | 307 | 308 => {
                let location = reply.location.ok_or("The server redirected without saying where to.")?;
                url = redirect_target(&url, &location)?;
            }
            status => return Err(format!("The font server answered {status} for {url}.")),
        }
    }
    Err("The font server redirected too many times.".into())
}

/// The font files a google/fonts `METADATA.pb` lists, once each, in order.
pub fn files_in_metadata(text: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(value) = line.trim().strip_prefix("filename:") else {
            continue;
        };
        let name = value.trim().trim_matches('"').to_string();
        if !files.contains(&name) {
            files.push(name);
        }
    }
    files
}

/// How far a family's download has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub files_done: usize,
    pub files: usize,
    pub bytes: u64,
}

/// Download every file of one family, each checked as a font, the whole
/// family within [`FAMILY_LIMIT_BYTES`]. Nothing is written to disk here.
pub fn download(
    transport: &dyn Transport,
    family: &Family,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<FontFile>, String> {
    if family.too_large() {
        return Err(format!("{} is {}, more than a download may be.", family.name, family.size_text()));
    }
    let metadata = get(transport, &family.metadata_url(), METADATA_LIMIT)?;
    let metadata = String::from_utf8(metadata).map_err(|_| "The family's file list is not text.".to_string())?;
    let names = files_in_metadata(&metadata);
    if names.is_empty() {
        return Err(format!("The font server lists no files for {}.", family.name));
    }
    // Every name is checked before any file is fetched, so a list with one
    // bad name in it fetches nothing at all.
    for name in &names {
        safe_file_name(name)?;
    }

    let mut files = Vec::new();
    let mut bytes = 0u64;
    progress(Progress { files_done: 0, files: names.len(), bytes });
    for (done, name) in names.iter().enumerate() {
        let left = FAMILY_LIMIT_BYTES.saturating_sub(bytes);
        let body = get(transport, &family.file_url(name), left)?;
        bytes += body.len() as u64;
        if bytes > FAMILY_LIMIT_BYTES {
            return Err(format!("{} came to more than the {} MB allowed.", family.name, FAMILY_LIMIT_BYTES >> 20));
        }
        files.push(FontFile::read(name, body)?);
        progress(Progress { files_done: done + 1, files: names.len(), bytes });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use super::*;
    use crate::catalogue::google;

    const INTER: &[u8] = include_bytes!("../../alterion-open-app-shell/assets/fonts/InterVariable.ttf");

    /// A server in memory: each address answers what the test says, and
    /// every address asked for is written down.
    #[derive(Default)]
    struct Fake {
        replies: HashMap<String, (u16, Option<String>, Vec<u8>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn answer(mut self, url: &str, status: u16, location: Option<&str>, body: &[u8]) -> Self {
            self.replies.insert(url.to_string(), (status, location.map(str::to_string), body.to_vec()));
            self
        }
    }

    impl Transport for Fake {
        fn get(&self, url: &str, _limit: u64) -> Result<Reply, String> {
            self.asked.borrow_mut().push(url.to_string());
            let (status, location, body) = self.replies.get(url).cloned().unwrap_or((404, None, Vec::new()));
            Ok(Reply { status, location, body })
        }
    }

    const GOOD: &str = "https://raw.githubusercontent.com/google/fonts/abc/ofl/carlito/Carlito-Regular.ttf";

    #[test]
    fn only_the_allowed_host_and_path_over_https_pass() {
        assert_eq!(allowed(GOOD), Ok(()));
        assert_eq!(allowed("https://RAW.githubusercontent.com/google/fonts/abc/ofl/x/X.ttf"), Ok(()));
        for url in [
            "http://raw.githubusercontent.com/google/fonts/abc/ofl/carlito/Carlito-Regular.ttf",
            "ftp://raw.githubusercontent.com/google/fonts/x.ttf",
            "https://example.com/google/fonts/x.ttf",
            "https://raw.githubusercontent.com.example.com/google/fonts/x.ttf",
            "https://evil.raw.githubusercontent.com/google/fonts/x.ttf",
            "https://github.com/google/fonts/x.ttf",
            "https://fonts.gstatic.com/s/x.ttf",
            "https://user@raw.githubusercontent.com/google/fonts/x.ttf",
            "https://raw.githubusercontent.com:8443/google/fonts/x.ttf",
            "https://raw.githubusercontent.com/someone/else/x.ttf",
            "https://raw.githubusercontent.com/google/fontsevil/x.ttf",
            "https://raw.githubusercontent.com/google/fonts/../../someone/x.ttf",
            "https://raw.githubusercontent.com/google/fonts/%2e%2e/x.ttf",
            "https://raw.githubusercontent.com/google/fonts/a%2Fb.ttf",
            "https://raw.githubusercontent.com/google/fonts/x.ttf?redirect=evil",
            "https://raw.githubusercontent.com/google/fonts/x.ttf#frag",
            "https://raw.githubusercontent.com/google/fonts//x.ttf",
            "https://raw.githubusercontent.com",
            "raw.githubusercontent.com/google/fonts/x.ttf",
        ] {
            assert!(allowed(url).is_err(), "{url} was allowed");
        }
    }

    #[test]
    fn redirects_off_the_list_are_not_followed() {
        assert_eq!(
            redirect_target(GOOD, "/google/fonts/def/ofl/carlito/Carlito-Regular.ttf"),
            Ok("https://raw.githubusercontent.com/google/fonts/def/ofl/carlito/Carlito-Regular.ttf".into())
        );
        for location in [
            "https://example.com/x.ttf",
            "http://raw.githubusercontent.com/google/fonts/x.ttf",
            "//example.com/google/fonts/x.ttf",
            "/someone/else/x.ttf",
            "x.ttf",
            "javascript:alert(1)",
        ] {
            assert!(redirect_target(GOOD, location).is_err(), "{location} was followed");
        }

        // And through `get`: the redirect comes back, its target is never asked for.
        let fake = Fake::default().answer(GOOD, 302, Some("https://example.com/Carlito-Regular.ttf"), b"");
        assert!(get(&fake, GOOD, 1024).is_err());
        assert_eq!(*fake.asked.borrow(), [GOOD]);

        // A redirect to an allowed address is followed, once checked.
        let next = "https://raw.githubusercontent.com/google/fonts/def/ofl/carlito/Carlito-Regular.ttf";
        let fake = Fake::default().answer(GOOD, 301, Some(next), b"").answer(next, 200, None, b"body");
        assert_eq!(get(&fake, GOOD, 1024), Ok(b"body".to_vec()));
    }

    #[test]
    fn a_disallowed_address_is_never_asked_for() {
        let fake = Fake::default();
        assert!(get(&fake, "https://example.com/google/fonts/x.ttf", 1024).is_err());
        assert!(fake.asked.borrow().is_empty());
    }

    #[test]
    fn a_redirect_loop_gives_up() {
        let fake = Fake::default().answer(GOOD, 302, Some(GOOD), b"");
        assert!(get(&fake, GOOD, 1024).is_err());
        assert_eq!(fake.asked.borrow().len(), MAX_REDIRECTS + 1);
    }

    #[test]
    fn a_body_over_the_limit_is_refused() {
        let fake = Fake::default().answer(GOOD, 200, None, &[0u8; 100]);
        assert!(get(&fake, GOOD, 99).is_err());
        assert!(get(&fake, GOOD, 100).is_ok());
    }

    #[test]
    fn the_file_list_is_read_from_metadata() {
        let text = "name: \"Carlito\"\nfonts {\n  filename: \"Carlito-Regular.ttf\"\n}\nfonts {\n  filename: \"Carlito-Bold.ttf\"\n}\nfonts {\n  filename: \"Carlito-Regular.ttf\"\n}\n";
        assert_eq!(files_in_metadata(text), ["Carlito-Regular.ttf", "Carlito-Bold.ttf"]);
    }

    #[test]
    fn a_family_downloads_and_every_file_is_checked() {
        let family = google("Carlito").expect("Carlito");
        let metadata = "fonts {\n  filename: \"Carlito-Regular.ttf\"\n}\n";
        let fake = Fake::default()
            .answer(&family.metadata_url(), 200, None, metadata.as_bytes())
            .answer(&family.file_url("Carlito-Regular.ttf"), 200, None, INTER);
        let mut seen = Vec::new();
        let files = download(&fake, &family, &mut |p| seen.push(p)).expect("downloads");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name, "Carlito-Regular.ttf");
        assert_eq!(seen.last().map(|p| p.files_done), Some(1));

        // Not a font: refused, whatever it is called.
        let fake = Fake::default()
            .answer(&family.metadata_url(), 200, None, metadata.as_bytes())
            .answer(&family.file_url("Carlito-Regular.ttf"), 200, None, b"<html>rate limited</html>");
        assert!(download(&fake, &family, &mut |_| {}).is_err());
    }

    #[test]
    fn a_file_list_with_a_bad_name_fetches_nothing() {
        let family = google("Carlito").expect("Carlito");
        let metadata = "fonts {\n  filename: \"Carlito-Regular.ttf\"\n}\nfonts {\n  filename: \"../../.bashrc\"\n}\n";
        let fake = Fake::default().answer(&family.metadata_url(), 200, None, metadata.as_bytes());
        assert!(download(&fake, &family, &mut |_| {}).is_err());
        assert_eq!(fake.asked.borrow().len(), 1, "only the file list was asked for");
    }
}
