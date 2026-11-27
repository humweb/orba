use std::sync::OnceLock;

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
