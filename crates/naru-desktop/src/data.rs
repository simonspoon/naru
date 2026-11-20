//! The data layer (task 2892): one background thread owns the `Store`, the
//! same `naru::core` store the CLI opens, and the UI sends it closures.
//!
//! Reads and writes are `core` calls, never HTTP: the app calls the function
//! the CLI calls. A write side effect that lives only in an `api.rs` handler
//! must move into `core` before a screen relies on it.
//!
//! The thread also polls `PRAGMA data_version` and reports on [`Changes`]
//! when another process (the CLI, serve, an agent) committed. That number
//! does not move for this connection's own writes, so a screen that writes
//! reloads what it shows itself.

use futures::channel::{mpsc, oneshot};
use naru::core::Store;
use std::path::PathBuf;
use std::time::Duration;

/// How often the thread checks for another process's commits.
pub const POLL: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum Error {
    /// The store never opened (or the dev guard refused it); every call
    /// answers with the same reason.
    Open(String),
    Store(naru::core::Error),
    /// The data thread is gone (the app is shutting down).
    Closed,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Open(why) => write!(f, "could not open the database: {why}"),
            Error::Store(e) => write!(f, "{e}"),
            Error::Closed => write!(f, "the data thread has stopped"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One `()` per observed outside commit.
pub type Changes = mpsc::UnboundedReceiver<()>;

type Job = Box<dyn FnOnce(std::result::Result<&mut Store, &str>) + Send>;

/// Opens a store the way the data thread did (guard included).
type Opener = std::sync::Arc<dyn Fn() -> std::result::Result<Store, String> + Send + Sync>;

/// A handle to the data thread. Dropping every clone stops it.
#[derive(Clone)]
pub struct Data {
    jobs: std::sync::mpsc::Sender<Job>,
    opener: Opener,
}

impl Data {
    /// The app's store: `Store::open_default()` (`NARU_DB`, else the
    /// platform data dir), refused by [`crate::guard::check`] in a dev build
    /// pointed at the real data.
    pub fn open_default() -> (Data, Changes) {
        Data::start(|| {
            crate::guard::check()?;
            Store::open_default().map_err(|e| e.to_string())
        })
    }

    /// A store on an explicit file (tests).
    pub fn open(path: PathBuf) -> (Data, Changes) {
        Data::start(move || Store::open(&path).map_err(|e| e.to_string()))
    }

    fn start(
        open: impl Fn() -> std::result::Result<Store, String> + Send + Sync + 'static,
    ) -> (Data, Changes) {
        let opener: Opener = std::sync::Arc::new(open);
        let thread_opener = opener.clone();
        let (jobs, inbox) = std::sync::mpsc::channel::<Job>();
        let (changed, changes) = mpsc::unbounded();
        std::thread::Builder::new()
            .name("naru-data".into())
            .spawn(move || {
                let mut store = thread_opener();
                let version = |s: &Store| s.data_version().ok();
                let mut seen = store.as_ref().ok().and_then(version);
                loop {
                    match inbox.recv_timeout(POLL) {
                        Ok(job) => job(store.as_mut().map_err(|e| e.as_str())),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    let now = store.as_ref().ok().and_then(version);
                    if now != seen {
                        seen = now;
                        // Nobody listening is fine: calls are still served.
                        let _ = changed.unbounded_send(());
                    }
                }
            })
            .expect("spawn the data thread");
        (Data { jobs, opener }, changes)
    }

    /// A second connection to the same store, opened as the data thread opened
    /// its own (the dev guard included). For work too long to hold the shared
    /// thread (the CC index reset): run it off the main thread, and let SQLite's
    /// busy timeout order its writes against the data thread's.
    pub fn open_store(&self) -> std::result::Result<Store, String> {
        (self.opener)()
    }

    /// Runs `f` against the store on the data thread; await the answer.
    /// `f` must not panic: that ends the thread, and every later call
    /// answers [`Error::Closed`].
    pub fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> naru::core::Result<T> + Send + 'static,
    ) -> impl Future<Output = Result<T>> + Send + 'static {
        let (answer, rx) = oneshot::channel();
        // A send error means the thread is gone; the dropped `answer` then
        // resolves `rx` to `Closed` below.
        let _ = self.jobs.send(Box::new(move |store| {
            let _ = answer.send(match store {
                Ok(store) => f(store).map_err(Error::Store),
                Err(why) => Err(Error::Open(why.to_string())),
            });
        }));
        async move { rx.await.unwrap_or(Err(Error::Closed)) }
    }
}
