//! One bounded worker pool for Flexdrum's CPU-heavy kernels: image bands, tiles, focus tiles,
//! dust candidates, Deflate strips. It sits below `fff-format` (whose downscale and Deflate reads
//! use it) and `flexdrum-imaging`, so every crate shares the same threads.
//!
//! [`map`] is the way in: `f` of each item, the results in the items' order. The calling thread
//! works through the items too, helped by up to [`threads`]` - 1` workers, so a pool of one runs
//! everything on the caller, and nested calls cannot deadlock: a thread only ever waits for
//! items already running on other threads. Callers split their work by [`threads`] at most and
//! get the same answer however it is split, so results never depend on the pool's size.
//!
//! Work started inside [`background`] (scan finishing, focus measuring, tile prefetch) waits
//! behind everything else in the queue, and its threads run at background priority through the
//! function given to [`configure`] (the app passes its `platform::set_thread_background`;
//! without one, priorities are left alone).
//!
//! Work that needs a thread of its own beside the pool (a stream feeding a pipeline, an encoder
//! fed by a render) starts it with [`spawn`], which names it and gives it its starter's priority.

use std::any::Any;
use std::cell::Cell;
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// Sets the pool's size, `threads` working at once on one call (None: one per core), whether
/// its workers run everything at background priority (`all_background`: normal jobs still go
/// first, but the threads that call [`map`] are the only ones at their own priority), and the
/// function that lowers (`true`) or restores (`false`) the calling thread's priority. Calls
/// already running finish as they started; surplus workers leave once idle.
pub fn configure(threads: Option<NonZeroUsize>, all_background: bool, set_background: fn(bool)) {
    let p = pool();
    let mut s = lock(&p.state);
    s.size = threads.map_or_else(cores, NonZeroUsize::get);
    s.all_background = all_background;
    s.set_background = set_background;
    SIZE.store(s.size, Ordering::Relaxed);
    drop(s);
    p.wake.notify_all();
}

/// Threads that work on one call at once (the caller included): the most parts worth splitting
/// a job into.
pub fn threads() -> usize {
    match SIZE.load(Ordering::Relaxed) {
        0 => cores(),
        n => n,
    }
}

/// Runs `f` on this thread at background priority, and every [`map`] it starts (nested ones
/// included) behind normal work, also at background priority. Restores the thread after.
pub fn background<R>(f: impl FnOnce() -> R) -> R {
    if BACKGROUND.get() {
        return f();
    }
    struct Restore(fn(bool));
    impl Drop for Restore {
        fn drop(&mut self) {
            BACKGROUND.set(false);
            (self.0)(false);
        }
    }
    let set = lock(&pool().state).set_background;
    set(true);
    BACKGROUND.set(true);
    let _restore = Restore(set);
    f()
}

/// Starts `f` on a new thread of `scope` called `name`, at this thread's priority: inside
/// [`background`] it runs in the background too, and so does every [`map`] it starts. Panics
/// if the system cannot start a thread, as [`std::thread::Scope::spawn`] does.
pub fn spawn<'scope, R>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    name: &str,
    f: impl FnOnce() -> R + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, R>
where
    R: Send + 'scope,
{
    let in_background = BACKGROUND.get();
    std::thread::Builder::new()
        .name(name.into())
        .spawn_scoped(
            scope,
            move || {
                if in_background { background(f) } else { f() }
            },
        )
        .expect("start a thread")
}

/// `f` of each item on the pool, the results in the items' order. A panic in `f` is raised
/// here, once no item is running any more.
pub fn map<I, R, F>(items: I, f: F) -> Vec<R>
where
    I: IntoIterator,
    I::Item: Send,
    R: Send,
    F: Fn(I::Item) -> R + Sync,
{
    let items: Vec<I::Item> = items.into_iter().collect();
    if items.len() <= 1 || threads() <= 1 {
        return items.into_iter().map(f).collect();
    }
    let items: Vec<Mutex<Option<I::Item>>> =
        items.into_iter().map(|t| Mutex::new(Some(t))).collect();
    let out: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    run(items.len(), &|i| {
        let item = lock(&items[i]).take().expect("each item runs once");
        let r = f(item);
        *lock(&out[i]) = Some(r);
    });
    out.into_iter()
        .map(|r| {
            r.into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .expect("every item ran")
        })
        .collect()
}

/// The size set by [`configure`]; 0 until then (one per core).
static SIZE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Whether this thread is running background work.
    static BACKGROUND: Cell<bool> = const { Cell::new(false) };
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Pool {
    state: Mutex<State>,
    /// Signalled when a job is queued or the size changes.
    wake: Condvar,
}

struct State {
    size: usize,
    /// Worker threads alive; at most `size - 1` once the surplus has left.
    workers: usize,
    /// Workers run normal jobs at background priority too.
    all_background: bool,
    set_background: fn(bool),
    /// Jobs with items not yet claimed, oldest first; background ones only run when no normal
    /// one is waiting.
    normal: VecDeque<Arc<Job>>,
    background: VecDeque<Arc<Job>>,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool {
        state: Mutex::new(State {
            size: threads(),
            workers: 0,
            all_background: false,
            set_background: |_| {},
            normal: VecDeque::new(),
            background: VecDeque::new(),
        }),
        wake: Condvar::new(),
    })
}

/// One [`map`] call: items `0..len`, claimed one at a time by whichever thread gets there.
struct Job {
    /// Runs item `i`. Borrowed from [`run`]'s caller with its lifetime erased; see there.
    item: *const (dyn Fn(usize) + Sync),
    len: usize,
    next: AtomicUsize,
    background: bool,
    /// Items not finished yet, and the signal when that reaches 0.
    left: Mutex<usize>,
    finished: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

// SAFETY: `item` points at a `Sync` closure, and is only called while it is alive (see `run`).
unsafe impl Send for Job {}
// SAFETY: as above; everything else is atomics and mutexes.
unsafe impl Sync for Job {}

impl Job {
    /// Claims and runs items until none are left to claim.
    fn work(&self) {
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            if i >= self.len {
                return;
            }
            // SAFETY: item `i` was claimed, so it has not finished, so `run` has not returned
            // and the closure is alive.
            let item = unsafe { &*self.item };
            if let Err(e) = catch_unwind(AssertUnwindSafe(|| item(i))) {
                lock(&self.panic).get_or_insert(e);
            }
            let mut left = lock(&self.left);
            *left -= 1;
            if *left == 0 {
                self.finished.notify_all();
            }
        }
    }

    fn claimed(&self) -> bool {
        self.next.load(Ordering::Relaxed) >= self.len
    }
}

/// Runs `item(0..len)` on this thread and the workers, and returns once all have finished.
fn run(len: usize, item: &(dyn Fn(usize) + Sync)) {
    // SAFETY: only the lifetime changes. Nothing calls `item` after this function returns: it
    // waits until every claimed item has finished, and once all are claimed none can be again.
    let item: *const (dyn Fn(usize) + Sync + 'static) =
        unsafe { std::mem::transmute::<*const (dyn Fn(usize) + Sync + '_), _>(item as *const _) };
    let job = Arc::new(Job {
        item,
        len,
        next: AtomicUsize::new(0),
        background: BACKGROUND.get(),
        left: Mutex::new(len),
        finished: Condvar::new(),
        panic: Mutex::new(None),
    });
    let p = pool();
    {
        let mut s = lock(&p.state);
        while s.workers + 1 < s.size {
            let spawned = std::thread::Builder::new()
                .name("flexdrum-pool".into())
                .spawn(worker);
            if spawned.is_err() {
                // The caller does the work alone.
                break;
            }
            s.workers += 1;
        }
        let queue = if job.background {
            &mut s.background
        } else {
            &mut s.normal
        };
        queue.push_back(job.clone());
    }
    p.wake.notify_all();
    job.work();
    {
        let mut s = lock(&p.state);
        s.normal.retain(|j| !Arc::ptr_eq(j, &job));
        s.background.retain(|j| !Arc::ptr_eq(j, &job));
    }
    let mut left = lock(&job.left);
    while *left > 0 {
        left = job.finished.wait(left).unwrap_or_else(|e| e.into_inner());
    }
    drop(left);
    if let Some(e) = lock(&job.panic).take() {
        resume_unwind(e);
    }
}

/// A worker: takes the oldest job with items left, normal before background, at that job's
/// priority (background for every job when the pool is set so), until the pool shrinks below
/// it.
fn worker() {
    let p = pool();
    let mut lowered = false;
    // Normal priority, whatever the thread that started this one runs at.
    (lock(&p.state).set_background)(false);
    loop {
        let (job, low, set_background) = {
            let mut s = lock(&p.state);
            loop {
                if s.workers + 1 > s.size {
                    s.workers -= 1;
                    return;
                }
                if let Some(job) = next_job(&mut s) {
                    let low = job.background || s.all_background;
                    break (job, low, s.set_background);
                }
                s = p.wake.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        if low != lowered {
            lowered = low;
            set_background(lowered);
        }
        // A worker lowered for every job counts as background inside it too, so `background`
        // there does not raise it again on the way out.
        BACKGROUND.set(lowered);
        job.work();
    }
}

/// The oldest normal job with items left, else the oldest background one; drops the claimed
/// ones it passes.
fn next_job(s: &mut State) -> Option<Arc<Job>> {
    for queue in [&mut s.normal, &mut s.background] {
        while let Some(job) = queue.front() {
            if !job.claimed() {
                return Some(job.clone());
            }
            queue.pop_front();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn results_keep_the_items_order() {
        let v: Vec<usize> = (0..1000).collect();
        assert_eq!(
            map(&v, |&x| x * 2),
            (0..1000).map(|x| x * 2).collect::<Vec<_>>()
        );
        let owned: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        assert_eq!(map(owned.clone(), |s| s), owned);
        assert!(map(Vec::<u8>::new(), |x| x).is_empty());
    }

    #[test]
    fn mutable_chunks_are_filled_in_place() {
        let mut data = vec![0u32; 10_000];
        map(data.chunks_mut(97).enumerate(), |(i, c)| {
            c.iter_mut().for_each(|v| *v = i as u32)
        });
        assert!(data.iter().enumerate().all(|(k, &v)| v == (k / 97) as u32));
    }

    #[test]
    fn nested_calls_finish() {
        let sums = map(0..8, |a| {
            map(0..8, |b| {
                map(0..8, |c| a * 64 + b * 8 + c).iter().sum::<usize>()
            })
            .iter()
            .sum::<usize>()
        });
        assert_eq!(sums.iter().sum::<usize>(), (0..512).sum());
    }

    #[test]
    fn a_panic_reaches_the_caller() {
        let r = std::panic::catch_unwind(|| {
            map(0..64, |i| {
                if i == 3 {
                    panic!("item 3");
                }
            })
        });
        assert!(r.is_err());
    }

    #[test]
    fn spawn_runs_on_a_named_thread() {
        let name = std::thread::scope(|s| {
            spawn(s, "flexdrum-test", || {
                std::thread::current().name().map(str::to_owned)
            })
            .join()
            .unwrap()
        });
        assert_eq!(name.as_deref(), Some("flexdrum-test"));
    }

    /// One test changes the size and the priority function, so no other test sees them change
    /// mid-way (results never depend on either).
    #[test]
    fn size_and_background() {
        static LOWERED: AtomicUsize = AtomicUsize::new(0);
        static LOWERED_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
        fn set(on: bool) {
            if on {
                LOWERED.fetch_add(1, Ordering::Relaxed);
                if let Some(n) = std::thread::current().name() {
                    lock(&LOWERED_NAMES).push(n.to_owned());
                }
            }
        }
        // A pool of one runs on the caller.
        configure(NonZeroUsize::new(1), false, set);
        assert_eq!(threads(), 1);
        let me = std::thread::current().id();
        assert!(
            map(0..32, |_| std::thread::current().id())
                .iter()
                .all(|&t| t == me)
        );
        // A pool of three never has more than three at work on one call.
        configure(NonZeroUsize::new(3), false, set);
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        map(0..64, |_| {
            let n = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(2));
            now.fetch_sub(1, Ordering::SeqCst);
        });
        assert!((1..=3).contains(&most.load(Ordering::SeqCst)));
        // Background work lowers its caller and the workers that take it, and nested calls
        // stay in the background.
        let nested_background = AtomicBool::new(true);
        background(|| {
            map(0..16, |_| {
                if !BACKGROUND.get() {
                    nested_background.store(false, Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            })
        });
        assert!(nested_background.load(Ordering::Relaxed));
        assert!(LOWERED.load(Ordering::Relaxed) >= 1);
        assert!(!BACKGROUND.get());
        // A thread started inside background work runs in the background; one started outside
        // does not.
        std::thread::scope(|s| {
            spawn(s, "flexdrum-normal", || ()).join().unwrap();
            let r = background(|| spawn(s, "flexdrum-lowered", || 5).join().unwrap());
            assert_eq!(r, 5);
        });
        let names = lock(&LOWERED_NAMES);
        assert!(names.iter().any(|n| n == "flexdrum-lowered"));
        assert!(!names.iter().any(|n| n == "flexdrum-normal"));
        drop(names);
        // A pool set to run everything in the background lowers its workers for normal work
        // too (after a normal call has put them back to normal).
        let nap = |_| std::thread::sleep(std::time::Duration::from_millis(1));
        map(0..16, nap);
        lock(&LOWERED_NAMES).clear();
        configure(NonZeroUsize::new(3), true, set);
        map(0..16, nap);
        assert!(lock(&LOWERED_NAMES).iter().any(|n| n == "flexdrum-pool"));
        configure(None, false, set);
        assert_eq!(threads(), cores());
    }
}
