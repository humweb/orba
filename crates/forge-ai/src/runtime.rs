use std::sync::OnceLock;

use futures::channel::oneshot;
use futures::future::{Either, select};
use tokio::runtime::{Builder, Runtime};

/// The shared Tokio runtime providers run their network I/O on.
///
/// UI frameworks such as GPUI drive their own executor, which has no Tokio
/// reactor, so providers never assume they are polled inside Tokio.
pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("forge-ai")
            .enable_all()
            .build()
            .expect("failed to start the forge-ai runtime")
    })
}

/// Runs `work` on the shared runtime and hands back its result through a
/// future that can be awaited on any executor, including a UI thread.
/// Dropping that future abandons the work.
pub fn on_runtime<T: Send + 'static>(
    work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
) -> impl Future<Output = anyhow::Result<T>> + Send + 'static {
    let (mut tx, rx) = oneshot::channel();
    runtime().spawn(async move {
        // The receiver going away means the caller stopped waiting.
        if let Either::Left((result, _)) = select(Box::pin(work), tx.cancellation()).await {
            let _ = tx.send(result);
        }
    });
    async move { rx.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the work was abandoned"))) }
}
