//! What another thread makes, so that the window goes on meanwhile.
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread,
    time::{Duration, Instant},
};

/// How long the window waits before it goes on without the result. Most files need less, and
/// nothing then shows an older state in between.
const PATIENCE: Duration = Duration::from_millis(20);
/// After this time, the user is told what is being made.
const SLOW: Duration = Duration::from_millis(200);
const STOPPED: &str = "le travail s'est arrêté";

pub struct Later<T> {
    result: Receiver<Result<T, String>>,
    since: Instant,
}

impl<T: Send + 'static> Later<T> {
    pub fn new(make: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (sender, result) = channel();
        // Nobody listens any more if the tab was closed meanwhile.
        thread::spawn(move || drop(sender.send(make())));
        Self { result, since: Instant::now() }
    }

    /// The result, or nothing until it is there.
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.result.recv_timeout(PATIENCE.saturating_sub(self.since.elapsed())) {
            Ok(result) => Some(result),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Err(STOPPED.into())),
        }
    }

    /// The result, however long it takes.
    pub fn wait(self) -> Result<T, String> {
        self.result.recv().unwrap_or_else(|_| Err(STOPPED.into()))
    }

    pub fn slow(&self) -> bool {
        self.since.elapsed() > SLOW
    }
}
