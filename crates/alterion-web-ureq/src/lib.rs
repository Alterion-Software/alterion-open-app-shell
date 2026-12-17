//! ureq's blocking client, as far as the Alterion applications use it, for the
//! browser.
//!
//! A browser has no sockets for a program to open. What it has is `fetch`.
//! Call sites that go through [`CallAsync`] and [`SendAsync`] (`call_async`,
//! `send_async` and the rest) wait for it without holding the page still, and
//! keep their deadline by aborting the request. On the desktop the same names
//! are the blocking calls, made where they stand on the worker thread
//! `alterion_shell::background::off_thread_async` runs them on.
//!
//! The blocking calls (`call`, `send`) still work in the browser, through a
//! synchronous `XMLHttpRequest`, for code that has not moved yet. They hold
//! the page still while they wait, and they cannot time out.
//!
//! Either way the browser does the networking: TLS, redirects and
//! certificates included, and a cross origin answer is only readable when the
//! server allows it (CORS). A refused or unreachable request comes back as
//! [`Error::ConnectionFailed`].
//!
//! On the desktop this crate is ureq, re-exported, and none of the rest of it
//! is compiled.

#[cfg(not(target_family = "wasm"))]
pub use real_ureq::*;

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use real_ureq::http::Response;
    use real_ureq::typestate::{WithBody, WithoutBody};
    use real_ureq::{Body, Error, RequestBuilder};

    /// `call`, under the name the browser build waits on.
    #[allow(async_fn_in_trait)]
    pub trait CallAsync {
        async fn call_async(self) -> Result<Response<Body>, Error>;
    }

    /// `send` and the rest, under the names the browser build waits on.
    #[allow(async_fn_in_trait)]
    pub trait SendAsync {
        async fn send_async(self, body: Vec<u8>) -> Result<Response<Body>, Error>;
        async fn send_empty_async(self) -> Result<Response<Body>, Error>;
        async fn send_form_async(self, fields: Vec<(String, String)>) -> Result<Response<Body>, Error>;
    }

    impl CallAsync for RequestBuilder<WithoutBody> {
        async fn call_async(self) -> Result<Response<Body>, Error> {
            self.call()
        }
    }

    impl SendAsync for RequestBuilder<WithBody> {
        async fn send_async(self, body: Vec<u8>) -> Result<Response<Body>, Error> {
            self.send(body)
        }
        async fn send_empty_async(self) -> Result<Response<Body>, Error> {
            self.send_empty()
        }
        async fn send_form_async(self, fields: Vec<(String, String)>) -> Result<Response<Body>, Error> {
            self.send_form(fields.iter().map(|(key, value)| (key.as_str(), value.as_str())))
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub use desktop::{CallAsync, SendAsync};

#[cfg(target_family = "wasm")]
mod web;
#[cfg(target_family = "wasm")]
pub use web::*;
