//! The browser's client. See the crate's documentation.
use std::fmt;
use std::marker::PhantomData;
use std::time::Duration;

/// The request types ureq tells apart by whether they carry a body.
pub mod typestate {
    /// GET, DELETE.
    pub struct WithoutBody;
    /// POST, PUT.
    pub struct WithBody;
}

use typestate::{WithBody, WithoutBody};

/// Why a request did not come back with an answer to read.
#[derive(Debug, Clone)]
pub enum Error {
    HostNotFound,
    ConnectionFailed,
    Timeout(Timeout),
    StatusCode(u16),
    BadUri(String),
    Tls(&'static str),
    Rustls(String),
    BodyExceedsLimit(u64),
    Other(String),
}

/// Which deadline passed. Kept for the shape of ureq's error; a blocking
/// browser request has no deadline of its own.
#[derive(Debug, Clone, Copy)]
pub enum Timeout {
    Global,
    Connect,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::HostNotFound => write!(f, "host not found"),
            Error::ConnectionFailed => write!(f, "the browser could not reach the server (offline, or refused by CORS)"),
            Error::Timeout(_) => write!(f, "timed out"),
            Error::StatusCode(code) => write!(f, "http status: {code}"),
            Error::BadUri(uri) => write!(f, "bad uri: {uri}"),
            Error::Tls(why) => write!(f, "tls: {why}"),
            Error::Rustls(why) => write!(f, "tls: {why}"),
            Error::BodyExceedsLimit(limit) => write!(f, "the body is larger than {limit} bytes"),
            Error::Other(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

/// A status code, read the way the call sites read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusCode(u16);

impl StatusCode {
    pub fn as_u16(&self) -> u16 {
        self.0
    }
}

/// One header's value.
#[derive(Debug, Clone)]
pub struct HeaderValue(String);

impl HeaderValue {
    pub fn to_str(&self) -> Result<&str, Error> {
        Ok(&self.0)
    }
}

/// The answer's headers, names lower cased.
#[derive(Debug, Clone, Default)]
pub struct HeaderMap(Vec<(String, HeaderValue)>);

impl HeaderMap {
    pub fn get(&self, name: &str) -> Option<&HeaderValue> {
        let name = name.to_ascii_lowercase();
        self.0.iter().find(|(key, _)| *key == name).map(|(_, value)| value)
    }
}

/// How one request, or every request an agent makes, behaves.
#[derive(Debug, Clone)]
pub struct Config {
    http_status_as_error: bool,
    https_only: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { http_status_as_error: true, https_only: false }
    }
}

/// Builds an agent's [`Config`].
pub struct AgentConfigBuilder(Config);

impl AgentConfigBuilder {
    pub fn https_only(mut self, on: bool) -> Self {
        self.0.https_only = on;
        self
    }
    pub fn max_redirects(self, _: u32) -> Self {
        self
    }
    pub fn max_redirects_will_error(self, _: bool) -> Self {
        self
    }
    pub fn http_status_as_error(mut self, on: bool) -> Self {
        self.0.http_status_as_error = on;
        self
    }
    pub fn timeout_connect(self, _: Option<Duration>) -> Self {
        self
    }
    pub fn timeout_global(self, _: Option<Duration>) -> Self {
        self
    }
    pub fn build(self) -> Config {
        self.0
    }
}

/// A client with settings of its own.
#[derive(Debug, Clone, Default)]
pub struct Agent {
    config: Config,
}

impl Agent {
    pub fn config_builder() -> AgentConfigBuilder {
        AgentConfigBuilder(Config::default())
    }
    pub fn new_with_config(config: Config) -> Self {
        Agent { config }
    }
    pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder<WithoutBody> {
        RequestBuilder::new("GET", url.as_ref(), self.config.clone())
    }
    pub fn delete(&self, url: impl AsRef<str>) -> RequestBuilder<WithoutBody> {
        RequestBuilder::new("DELETE", url.as_ref(), self.config.clone())
    }
    pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder<WithBody> {
        RequestBuilder::new("POST", url.as_ref(), self.config.clone())
    }
    pub fn put(&self, url: impl AsRef<str>) -> RequestBuilder<WithBody> {
        RequestBuilder::new("PUT", url.as_ref(), self.config.clone())
    }
}

pub fn get(url: impl AsRef<str>) -> RequestBuilder<WithoutBody> {
    Agent::default().get(url)
}
pub fn delete(url: impl AsRef<str>) -> RequestBuilder<WithoutBody> {
    Agent::default().delete(url)
}
pub fn post(url: impl AsRef<str>) -> RequestBuilder<WithBody> {
    Agent::default().post(url)
}
pub fn put(url: impl AsRef<str>) -> RequestBuilder<WithBody> {
    Agent::default().put(url)
}

/// A request being put together.
pub struct RequestBuilder<B> {
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    config: Config,
    body: PhantomData<B>,
}

impl<B> RequestBuilder<B> {
    fn new(method: &'static str, url: &str, config: Config) -> Self {
        RequestBuilder {
            method,
            url: url.to_string(),
            headers: Vec::new(),
            config,
            body: PhantomData,
        }
    }

    pub fn header(mut self, name: impl ToString, value: impl ToString) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn config(self) -> RequestConfig<B> {
        RequestConfig(self)
    }

    fn run(self, body: Option<Vec<u8>>) -> Result<Response, Error> {
        if self.config.https_only && !self.url.starts_with("https://") {
            return Err(Error::BadUri(self.url));
        }
        let response = transport(self.method, &self.url, &self.headers, body.as_deref())?;
        if self.config.http_status_as_error && response.status.0 >= 400 {
            return Err(Error::StatusCode(response.status.0));
        }
        Ok(response)
    }
}

impl RequestBuilder<WithoutBody> {
    pub fn call(self) -> Result<Response, Error> {
        self.run(None)
    }
}

impl RequestBuilder<WithBody> {
    pub fn send(self, body: impl AsRef<[u8]>) -> Result<Response, Error> {
        self.run(Some(body.as_ref().to_vec()))
    }

    pub fn send_empty(self) -> Result<Response, Error> {
        self.run(None)
    }

    pub fn send_form<'a>(self, fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Response, Error> {
        let body = fields
            .into_iter()
            .map(|(key, value)| format!("{}={}", form_encode(key), form_encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        self.header("Content-Type", "application/x-www-form-urlencoded")
            .run(Some(body.into_bytes()))
    }
}

/// `request.config()...build()`, for one request's settings.
pub struct RequestConfig<B>(RequestBuilder<B>);

impl<B> RequestConfig<B> {
    pub fn http_status_as_error(mut self, on: bool) -> Self {
        self.0.config.http_status_as_error = on;
        self
    }
    pub fn timeout_global(self, _: Option<Duration>) -> Self {
        self
    }
    pub fn timeout_connect(self, _: Option<Duration>) -> Self {
        self
    }
    pub fn max_redirects(self, _: u32) -> Self {
        self
    }
    pub fn build(self) -> RequestBuilder<B> {
        self.0
    }
}

/// An answer, read whole when it arrived.
pub struct Response {
    status: StatusCode,
    headers: HeaderMap,
    body: Body,
}

impl Response {
    pub fn status(&self) -> StatusCode {
        self.status
    }
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }
    pub fn body_mut(&mut self) -> &mut Body {
        &mut self.body
    }
    pub fn into_body(self) -> Body {
        self.body
    }
}

/// The body of an answer.
pub struct Body(Vec<u8>);

/// No ureq default limit is imposed here: the body is already in memory.
const UNLIMITED: u64 = u64::MAX;

impl Body {
    pub fn read_to_string(&mut self) -> Result<String, Error> {
        self.with_config().read_to_string()
    }
    pub fn read_to_vec(&mut self) -> Result<Vec<u8>, Error> {
        self.with_config().read_to_vec()
    }
    pub fn with_config(&mut self) -> BodyWithConfig<'_> {
        BodyWithConfig { body: self, limit: UNLIMITED }
    }
}

/// `body.with_config().limit(n)`.
pub struct BodyWithConfig<'a> {
    body: &'a mut Body,
    limit: u64,
}

impl BodyWithConfig<'_> {
    pub fn limit(mut self, limit: u64) -> Self {
        self.limit = limit;
        self
    }
    pub fn read_to_vec(self) -> Result<Vec<u8>, Error> {
        if self.body.0.len() as u64 > self.limit {
            return Err(Error::BodyExceedsLimit(self.limit));
        }
        Ok(std::mem::take(&mut self.body.0))
    }
    pub fn read_to_string(self) -> Result<String, Error> {
        let bytes = self.read_to_vec()?;
        String::from_utf8(bytes).map_err(|_| Error::Other("the body is not UTF-8".into()))
    }
}

fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => out.push(byte as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn transport(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<Response, Error> {
    use web_sys::XmlHttpRequest;

    let failed = |why: wasm_bindgen::JsValue| Error::Other(format!("{why:?}"));
    let request = XmlHttpRequest::new().map_err(failed)?;
    request
        .open_with_async(method, url, false)
        .map_err(|_| Error::BadUri(url.to_string()))?;
    for (name, value) in headers {
        // The browser owns some headers (Host, Content-Length); setting one
        // is refused, and the request goes on without it.
        let _ = request.set_request_header(name, value);
    }
    // A blocking request may not ask for an ArrayBuffer, so the bytes come
    // back as text in the one charset that maps every byte to a character.
    request.override_mime_type("text/plain; charset=x-user-defined").map_err(failed)?;
    let sent = match body {
        Some(bytes) => {
            let array = js_sys::Uint8Array::from(bytes);
            request.send_with_opt_buffer_source(Some(&array))
        }
        None => request.send(),
    };
    if sent.is_err() {
        return Err(Error::ConnectionFailed);
    }
    let status = request.status().map_err(failed)?;
    if status == 0 {
        return Err(Error::ConnectionFailed);
    }
    let text = request.response_text().map_err(failed)?.unwrap_or_default();
    let bytes = text.chars().map(|c| (c as u32 & 0xff) as u8).collect();
    let headers = request
        .get_all_response_headers()
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), HeaderValue(value.trim().to_string())))
        })
        .collect();
    Ok(Response { status: StatusCode(status), headers: HeaderMap(headers), body: Body(bytes) })
}

