//! For the UI scripts (`render-hold`): keeps the viewer's finished renders from landing, so that
//! a script can look at what shows until a new picture is ready.

use std::sync::{Mutex, PoisonError};
use std::task::{Poll, Waker};

struct Hold {
    on: bool,
    waiting: Vec<Waker>,
}

static HOLD: Mutex<Hold> = Mutex::new(Hold {
    on: false,
    waiting: Vec::new(),
});

/// Holds the renders that finish from now on, or lets them land.
pub fn hold_renders(on: bool) {
    let mut hold = HOLD.lock().unwrap_or_else(PoisonError::into_inner);
    hold.on = on;
    if !on {
        hold.waiting.drain(..).for_each(Waker::wake);
    }
}

/// Waits while renders are held.
pub(super) async fn released() {
    std::future::poll_fn(|cx| {
        let mut hold = HOLD.lock().unwrap_or_else(PoisonError::into_inner);
        if !hold.on {
            return Poll::Ready(());
        }
        hold.waiting.push(cx.waker().clone());
        Poll::Pending
    })
    .await;
}
