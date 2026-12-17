//! Reaching outside the application: a request failure put into words, and a
//! URL handed to the system browser.

/// Put a request failure into words that mean something to a person.
pub fn describe(error: &ureq::Error) -> String {
    match error {
        ureq::Error::HostNotFound => "the address does not resolve".into(),
        ureq::Error::ConnectionFailed => "nothing is answering at that address".into(),
        ureq::Error::Timeout(_) => "the server did not answer in time".into(),
        ureq::Error::StatusCode(code) => format!("the server answered with status {code}"),
        ureq::Error::BadUri(_) => "the address is not a valid one".into(),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => {
            "the server's certificate could not be trusted".into()
        }
        other => format!("the request did not go through ({other})"),
    }
}

/// Hand a URL to whatever the desktop uses to open one.
///
/// The system browser, not an embedded one: RFC 8252 is emphatic about it, and
/// the reasons are practical as well. The user can see the address bar and the
/// certificate, their password manager works, and a session they already have
/// with the identity provider is reused rather than asked for again.
#[cfg(target_family = "wasm")]
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    crate::web::open_tab(url).map_err(std::io::Error::other)
}

#[cfg(not(target_family = "wasm"))]
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};

    use crate::quiet::Quiet;

    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.quiet();
        command.arg(url);
        command
    };

    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.quiet();
        command.arg(url);
        command
    };

    #[cfg(target_os = "windows")]
    let mut command = {
        // Through the URL handler rather than `cmd /c start`, which would take
        // the ampersands between the query parameters as its own punctuation
        // and open the browser at a truncated address.
        let mut command = Command::new("rundll32.exe");
        command.quiet();
        command.arg("url.dll,FileProtocolHandler").arg(url);
        command
    };

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.quiet();
        command.arg(url);
        command
    };

    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}
