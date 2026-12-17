//! The page under the browser build: its local storage and its downloads.
//!
//! Small and synchronous on purpose. Everything here is called from places
//! that on the desktop read or write a file in passing, and keep doing so.

use std::path::Path;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// One entry from the page's local storage.
pub fn storage_get(key: &str) -> Option<String> {
    local_storage()?.get_item(key).ok().flatten()
}

/// Keep `value` under `key`. Quiet on failure, as a full disk is on the
/// desktop: the storage can be full, or switched off by the browser.
pub fn storage_set(key: &str, value: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(key, value);
    }
}

/// Forget `key`.
pub fn storage_remove(key: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.remove_item(key);
    }
}

/// Hand `bytes` to the browser as a download called `name`.
pub fn download(name: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let array = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::of1(&array);
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
        .map_err(|why| format!("{why:?}"))?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|why| format!("{why:?}"))?;
    let anchor: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(|why| format!("{why:?}"))?
        .dyn_into()
        .map_err(|_| "not an anchor")?;
    anchor.set_href(&url);
    anchor.set_download(name);
    anchor.click();
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

#[wasm_bindgen(inline_js = r#"
export function pick_file(accept) {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    if (accept) input.accept = accept;
    input.style.display = "none";
    document.body.appendChild(input);
    let settled = false;
    const done = (value) => { if (!settled) { settled = true; input.remove(); resolve(value); } };
    input.addEventListener("change", async () => {
      const file = input.files && input.files[0];
      if (!file) { done(null); return; }
      done([file.name, new Uint8Array(await file.arrayBuffer())]);
    });
    input.addEventListener("cancel", () => done(null));
    input.click();
  });
}
export function print_pdf(bytes) {
  const url = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
  const frame = document.createElement("iframe");
  frame.style.cssText = "position:fixed;width:0;height:0;border:0;right:0;bottom:0";
  frame.src = url;
  frame.onload = () => {
    try { frame.contentWindow.focus(); frame.contentWindow.print(); }
    catch (error) { window.open(url, "_blank"); }
    setTimeout(() => { frame.remove(); URL.revokeObjectURL(url); }, 120000);
  };
  document.body.appendChild(frame);
}
// Open a sign in popup now, while the click that asked for it still counts
// as one, and hand back a handle to send it on its way once the address is
// known. null when the browser blocked it.
export function open_sign_in_window() {
  const width = 520, height = 680;
  const left = Math.max(0, (screen.width - width) / 2);
  const top = Math.max(0, (screen.height - height) / 2);
  return window.open("about:blank", "alterion-sign-in",
    `popup,width=${width},height=${height},left=${left},top=${top}`);
}
// Send the popup to the provider and wait for oauth-callback.html, on this
// page's own origin, to post back what the provider redirected it with.
// Resolves with the query string, or rejects with why it did not arrive.
export function await_sign_in(popup, url, timeoutMillis) {
  return new Promise((resolve, reject) => {
    let finished = false;
    const finish = (settle, value) => {
      if (finished) return;
      finished = true;
      window.removeEventListener("message", heard);
      clearInterval(watch);
      clearTimeout(expiry);
      try { popup.close(); } catch (error) {}
      settle(value);
    };
    const heard = (event) => {
      if (event.origin !== location.origin || event.source !== popup) return;
      if (!event.data || typeof event.data.alterionSignIn !== "string") return;
      finish(resolve, event.data.alterionSignIn);
    };
    window.addEventListener("message", heard);
    const watch = setInterval(() => {
      if (popup.closed) finish(reject, "the sign in window was closed before it finished");
    }, 500);
    const expiry = setTimeout(() => finish(reject, "nobody finished signing in in time"), timeoutMillis);
    popup.location.href = url;
  });
}
export function open_blob(bytes, mime) {
  const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
  window.open(url, "_blank");
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = pick_file)]
    fn pick_file_js(accept: &str) -> js_sys::Promise;
    fn open_blob(bytes: &[u8], mime: &str);
    #[wasm_bindgen(js_name = print_pdf)]
    fn print_pdf_js(bytes: &[u8]);
    fn open_sign_in_window() -> JsValue;
    fn await_sign_in(popup: &JsValue, url: &str, timeout_millis: f64) -> js_sys::Promise;
}

/// The address a sign in in the browser is redirected back to: the
/// `oauth-callback.html` beside the page the application was loaded from.
/// This is the redirect URI the identity provider has to have registered.
pub fn sign_in_redirect_uri() -> Result<String, String> {
    let location = web_sys::window().ok_or("no window")?.location();
    let page = location.href().map_err(|_| "the page has no address")?;
    let url = web_sys::Url::new_with_base("oauth-callback.html", &page)
        .map_err(|_| "the page's address cannot be resolved against")?;
    Ok(url.href())
}

/// A sign in window, opened at once so the browser counts it as the person's
/// own doing.
pub struct SignInWindow(JsValue);

impl SignInWindow {
    /// Open it, or say the browser would not.
    pub fn open() -> Result<SignInWindow, String> {
        let popup = open_sign_in_window();
        if popup.is_null() || popup.is_undefined() {
            return Err("the browser blocked the sign in window: allow pop ups for this page".into());
        }
        Ok(SignInWindow(popup))
    }

    /// Send it to `url` and wait for the provider's answer, as the query
    /// string the callback page was opened with.
    pub async fn answer(self, url: &str, timeout: std::time::Duration) -> Result<String, String> {
        let promise = await_sign_in(&self.0, url, timeout.as_millis() as f64);
        wasm_bindgen_futures::JsFuture::from(promise)
            .await
            .map(|query| query.as_string().unwrap_or_default())
            .map_err(|why| why.as_string().unwrap_or_else(|| "the sign in did not finish".into()))
    }
}

/// Print a PDF through the browser's print dialog.
pub fn print_pdf(bytes: &[u8]) -> Result<(), String> {
    print_pdf_js(bytes);
    Ok(())
}

/// Ask the person for a file from their computer. Must be called while a
/// click is being handled: the browser only opens its picker for one. The
/// future answers with the file's name and bytes, or `None` if they cancel.
pub fn pick_file(accept: &str) -> impl std::future::Future<Output = Option<(String, Vec<u8>)>> {
    let promise = pick_file_js(accept);
    async move {
        let picked = wasm_bindgen_futures::JsFuture::from(promise).await.ok()?;
        if picked.is_null() {
            return None;
        }
        let picked: js_sys::Array = picked.unchecked_into();
        let name = picked.get(0).as_string()?;
        let bytes = js_sys::Uint8Array::new(&picked.get(1)).to_vec();
        Some((name, bytes))
    }
}

/// The MIME type a file's extension says it is.
pub fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("pdf") => "application/pdf",
        Some("html" | "htm") => "text/html",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("csv") => "text/csv",
        Some("txt") => "text/plain",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// Download a file from the page's disk to the person's computer.
pub fn download_file(path: &Path) -> Result<(), String> {
    let bytes = alterion_fs::read(path).map_err(|why| why.to_string())?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".into());
    download(&name, mime_of(path), &bytes)
}

/// Open a file from the page's disk: in a tab when the browser can show it,
/// as a download when it cannot.
pub fn open_file(path: &Path) -> Result<(), String> {
    let mime = mime_of(path);
    if matches!(mime, "application/pdf" | "text/html" | "image/png" | "image/svg+xml" | "text/plain") {
        let bytes = alterion_fs::read(path).map_err(|why| why.to_string())?;
        open_blob(&bytes, mime);
        Ok(())
    } else {
        download_file(path)
    }
}

/// Open an address in a new tab.
pub fn open_tab(url: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or("no window")?;
    window.open_with_url_and_target(url, "_blank").map_err(|why| format!("{why:?}"))?;
    Ok(())
}
