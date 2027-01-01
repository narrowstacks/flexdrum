//! For the UI scripts: keeps finished background work from landing, so that a script can look at
//! what shows until it is ready. `render-hold` keeps the viewer's renders back, `load-hold` the
//! full pixels read from a file.

use std::sync::{Mutex, PoisonError};
use std::task::{Poll, Waker};

struct State {
    on: bool,
    waiting: Vec<Waker>,
}

/// One kind of work that can be held.
pub struct Hold(Mutex<State>);

/// The viewer's renders.
pub static RENDERS: Hold = Hold::new();
/// Full pixels read back from their file.
pub static LOADS: Hold = Hold::new();

impl Hold {
    const fn new() -> Hold {
        Hold(Mutex::new(State {
            on: false,
            waiting: Vec::new(),
        }))
    }

    /// Holds what finishes from now on, or lets it land.
    pub fn set(&self, on: bool) {
        let mut hold = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        hold.on = on;
        if !on {
            hold.waiting.drain(..).for_each(Waker::wake);
        }
    }

    /// Waits while the work is held.
    pub(super) async fn released(&self) {
        std::future::poll_fn(|cx| {
            let mut hold = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if !hold.on {
                return Poll::Ready(());
            }
            hold.waiting.push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }
}
