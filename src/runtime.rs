//! Dedicated Tokio runtime for the protocol core, plus the desktop-host
//! interface it uses to reach the UI without depending on a window toolkit.
use std::sync::{Arc, OnceLock};

pub trait DesktopHost: Send + Sync {
    fn emit(&self, event: &str, payload: serde_json::Value);
    fn dispatch(&self, callback: Box<dyn FnOnce() + Send>);
    fn open_main(&self);
    fn close_window(&self, label: &str);
    fn main_window_focused(&self) -> bool;
    fn refresh_tray(&self, devices: Vec<(String, String, String)>);
}

#[derive(Clone)]
pub struct AppHandle(Arc<dyn DesktopHost>);

impl AppHandle {
    pub fn new(host: impl DesktopHost + 'static) -> Self {
        Self(Arc::new(host))
    }

    pub fn emit(&self, event: &str, payload: impl serde::Serialize) -> anyhow::Result<()> {
        self.0.emit(event, serde_json::to_value(payload)?);
        Ok(())
    }

    pub fn run_on_main_thread(
        &self,
        callback: impl FnOnce() + Send + 'static,
    ) -> anyhow::Result<()> {
        self.0.dispatch(Box::new(callback));
        Ok(())
    }

    pub fn open_main(&self) {
        self.0.open_main();
    }
    pub fn close_window(&self, label: &str) {
        self.0.close_window(label);
    }
    pub fn main_window_focused(&self) -> bool {
        self.0.main_window_focused()
    }
    pub fn refresh_tray(&self, devices: Vec<(String, String, String)>) {
        self.0.refresh_tray(devices);
    }
}

/// Own the network runtime rather than borrowing the UI framework's executor.
///
/// The returned handle carries no cancellation: dropping it leaves the work
/// running. Use [`Task`] for anything whose lifetime should follow a window.
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .thread_name("velquo-service")
                .enable_all()
                .build()
                .expect("Failed to initialize service runtime")
        })
        .spawn(future)
}

/// A protocol-core task whose lifetime follows the UI task that awaits it.
///
/// Dropping this without awaiting aborts the work, which is what closing a
/// window means: a SFTP browse, download, delete, or file send must not keep
/// running once nothing can receive its result. Call [`Task::detach`] for the
/// rare job that has to outlive its caller.
pub struct Task<T> {
    handle: Option<tokio::task::JoinHandle<T>>,
}

impl<T> Task<T>
where
    T: Send + 'static,
{
    pub fn new<F>(future: F) -> Self
    where
        F: std::future::Future<Output = T> + Send + 'static,
    {
        Self {
            handle: Some(spawn(future)),
        }
    }

    /// Runs the work to completion even when the caller drops its interest.
    pub fn detach(mut self) {
        self.handle = None;
    }
}

impl<T> std::future::Future for Task<T>
where
    T: Send + 'static,
{
    type Output = Result<T, tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        match self.handle.as_mut() {
            Some(handle) => std::pin::Pin::new(handle).poll(cx),
            // Unreachable: `detach` consumes the task, so a detached handle can
            // never be polled.
            None => std::task::Poll::Pending,
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Task;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// Flips the flag when the task future is dropped, whether it finished or
    /// was aborted.
    struct Signal(Arc<AtomicBool>);

    impl Drop for Signal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[tokio::test]
    async fn dropping_an_unawaited_task_aborts_the_work() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let signal = Signal(Arc::clone(&cancelled));
        let task = Task::new(async move {
            let _signal = signal;
            std::future::pending::<()>().await;
        });
        drop(task);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(cancelled.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn a_detached_task_runs_to_completion() {
        let finished = Arc::new(AtomicBool::new(false));
        Task::new({
            let finished = Arc::clone(&finished);
            async move {
                finished.store(true, Ordering::Release);
            }
        })
        .detach();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(finished.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn awaiting_a_task_returns_its_output() {
        assert_eq!(Task::new(async { 41 + 1 }).await.unwrap(), 42);
    }
}
