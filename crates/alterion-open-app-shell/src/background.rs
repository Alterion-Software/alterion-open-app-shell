//! Blocking work, kept off the interface's thread.

use std::time::Duration;

/// How often a waiting task looks to see whether its worker has finished.
///
/// Short enough that a sign in landing feels immediate, long enough that
/// waiting five minutes for a browser costs a few thousand wake ups rather
/// than a core.
#[cfg(not(target_family = "wasm"))]
const LOOK_EVERY: Duration = Duration::from_millis(90);

/// Run blocking work on a thread of its own, and take the answer on the
/// interface's thread when it lands.
///
/// Every call to the account, the update server or a printer blocks, several of them for as long as a person
/// takes to finish a page in a browser. None of them may run where the
/// interface does, and none of them may be awaited by holding the interface
/// still, so the work goes to a thread and the wait becomes a poll.
///
/// `landed` is given `None` when the worker did not come back at all. That is
/// a panic, and the caller has to hear about it: the alternative is a button
/// that says it is still working for the rest of the session.
pub fn off_thread<T: Send + 'static>(
    cx: &mut gpui::App,
    work: impl FnOnce() -> T + Send + 'static,
    landed: impl FnOnce(Option<T>, &mut gpui::App) + 'static,
) {
    // A foreground task, so `landed` runs on the interface's thread with the
    // app in hand, which is the only place the plan may be written. The
    // worker is a plain thread rather than gpui's background executor
    // because a panic there has to be seen as `None`, not lost.
    //
    // The browser has one thread. There the work runs on it, after the frame
    // that started it has been drawn, so a button still shows that it was
    // pressed; the network calls inside are the browser's own and answer
    // there too.
    #[cfg(target_family = "wasm")]
    {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok();
            cx.update(|cx| landed(outcome, cx));
        })
        .detach();
    }
    #[cfg(not(target_family = "wasm"))]
    cx.spawn(async move |cx| {
        let worker = std::thread::spawn(work);
        while !worker.is_finished() {
            cx.background_executor().timer(LOOK_EVERY).await;
        }
        let outcome = worker.join().ok();
        cx.update(|cx| landed(outcome, cx));
    })
    .detach();
}
