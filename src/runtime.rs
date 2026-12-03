//! Desktop services used by the protocol core, independent of a window toolkit.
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
