use tokio::runtime::{Builder, Runtime};

pub fn build() -> Result<Runtime, String> {
    Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|err| format!("Could not start the runtime: {err}"))
}
