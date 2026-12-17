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
    timeout: Option<Duration>,
}

impl Default for Config {
    fn default() -> Self {
        Config { http_status_as_error: true, https_only: false, timeout: None }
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
    pub fn timeout_connect(mut self, timeout: Option<Duration>) -> Self {
        self.0.timeout = self.0.timeout.or(timeout);
        self
    }
    pub fn timeout_global(mut self, timeout: Option<Duration>) -> Self {
        self.0.timeout = timeout;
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

    async fn fetch(self, body: Option<Vec<u8>>) -> Result<Response, Error> {
        if self.config.https_only && !self.url.starts_with("https://") {
            return Err(Error::BadUri(self.url));
        }
        let timeout = self.config.timeout.unwrap_or(DEFAULT_TIMEOUT);
        let response = fetch(self.method, &self.url, &self.headers, body, timeout).await?;
        if self.config.http_status_as_error && response.status.0 >= 400 {
            return Err(Error::StatusCode(response.status.0));
        }
        Ok(response)
    }
}

/// How long a fetch may take when its caller set no deadline of its own.
///
/// ureq waits for ever by default. A browser tab that waits for ever looks
/// broken, so the web build gives up after two minutes.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// The calls that wait without holding the page still.
///
/// On the desktop these are the blocking calls, run where they stand (the
/// caller is already on a worker thread). In the browser they go through
/// `fetch`, and the deadline set with `timeout_global` is kept by aborting it.
#[allow(async_fn_in_trait)]
pub trait CallAsync {
    async fn call_async(self) -> Result<Response, Error>;
}

/// The same, for the requests that carry a body.
#[allow(async_fn_in_trait)]
pub trait SendAsync {
    async fn send_async(self, body: Vec<u8>) -> Result<Response, Error>;
    async fn send_empty_async(self) -> Result<Response, Error>;
    async fn send_form_async(self, fields: Vec<(String, String)>) -> Result<Response, Error>;
}

impl CallAsync for RequestBuilder<WithoutBody> {
    async fn call_async(self) -> Result<Response, Error> {
        self.fetch(None).await
    }
}

impl SendAsync for RequestBuilder<WithBody> {
    async fn send_async(self, body: Vec<u8>) -> Result<Response, Error> {
        self.fetch(Some(body)).await
    }
    async fn send_empty_async(self) -> Result<Response, Error> {
        self.fetch(None).await
    }
    async fn send_form_async(self, fields: Vec<(String, String)>) -> Result<Response, Error> {
        let body = form_body(fields.iter().map(|(key, value)| (key.as_str(), value.as_str())));
        self.header("Content-Type", "application/x-www-form-urlencoded")
            .fetch(Some(body.into_bytes()))
            .await
    }
}

fn form_body<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    fields
        .into_iter()
        .map(|(key, value)| format!("{}={}", form_encode(key), form_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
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
        let body = form_body(fields);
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
    pub fn timeout_global(mut self, timeout: Option<Duration>) -> Self {
        self.0.config.timeout = timeout;
        self
    }
    pub fn timeout_connect(mut self, timeout: Option<Duration>) -> Self {
        self.0.config.timeout = self.0.config.timeout.or(timeout);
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


/// One request through `fetch`, read whole, abandoned when `timeout` passes.
async fn fetch(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<Response, Error> {
    use std::cell::Cell;
    use std::rc::Rc;

    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::JsFuture;

    let failed = |why: wasm_bindgen::JsValue| Error::Other(format!("{why:?}"));
    let window = web_sys::window().ok_or_else(|| Error::Other("no window".into()))?;

    let init = web_sys::RequestInit::new();
    init.set_method(method);
    let sent_headers = web_sys::Headers::new().map_err(failed)?;
    for (name, value) in headers {
        // The browser owns a few headers (Host, Content-Length) and refuses
        // them; the request goes on without.
        let _ = sent_headers.append(name, value);
    }
    init.set_headers(&sent_headers);
    if let Some(bytes) = &body {
        init.set_body(&js_sys::Uint8Array::from(bytes.as_slice()));
    }

    let controller = web_sys::AbortController::new().map_err(failed)?;
    init.set_signal(Some(&controller.signal()));
    let expired = Rc::new(Cell::new(false));
    let on_expiry = {
        let expired = expired.clone();
        let controller = controller.clone();
        Closure::once(move || {
            expired.set(true);
            controller.abort();
        })
    };
    let millis = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let timer = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(on_expiry.as_ref().unchecked_ref(), millis)
        .map_err(failed)?;

    let outcome = async {
        let lost = |_| {
            if expired.get() { Error::Timeout(Timeout::Global) } else { Error::ConnectionFailed }
        };
        let answer: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
            .await
            .map_err(lost)?
            .unchecked_into();
        let status = answer.status();
        let mut received = Vec::new();
        if let Ok(Some(entries)) = js_sys::try_iter(&answer.headers()) {
            for entry in entries.flatten() {
                let pair: js_sys::Array = entry.unchecked_into();
                let name = pair.get(0).as_string().unwrap_or_default();
                let value = pair.get(1).as_string().unwrap_or_default();
                received.push((name.to_ascii_lowercase(), HeaderValue(value)));
            }
        }
        let buffer = JsFuture::from(answer.array_buffer().map_err(failed)?).await.map_err(lost)?;
        let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
        Ok(Response { status: StatusCode(status), headers: HeaderMap(received), body: Body(bytes) })
    }
    .await;

    window.clear_timeout_with_handle(timer);
    drop(on_expiry);
    outcome
}
