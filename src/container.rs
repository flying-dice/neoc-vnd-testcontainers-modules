//! Docker calls on a runtime of this module's own, and who owns a running container.
//!
//! Why a runtime of its own: a native module is built without mlua's `async` and `send` (module mode refuses both),
//! so a call cannot yield the script's coroutine as the linked `vnd:testcontainers_modules` did, and the module links
//! its own tokio, which has no reactor in neoc's threads. A call therefore **blocks the calling thread until the
//! container is ready, has failed, or has been stopped**. The runtime's two worker threads (`neoc-testcontainers`)
//! start on the first call and live as long as the process.
//!
//! `testcontainers` removes a container when its `ContainerAsync` is dropped (unless `TESTCONTAINERS_COMMAND=keep`),
//! and that drop needs a Tokio runtime to run on. A script's handle is dropped by Lua's collector, or when the Lua
//! state closes, on a thread that has none. Here the last owner of a container (a [`Running`]) lets `testcontainers`
//! drop it itself, **on this module's runtime** ([`release`]): the drop is driven there and waited for, so by the time
//! the handle is gone the container is, and the policy is `testcontainers`' own, `keep` included. `stop` stops the
//! container, reports what failed, and then releases it the same way.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use containers::testcontainers::core::ContainerPort;
use containers::testcontainers::runners::AsyncRunner;
use containers::testcontainers::{ContainerAsync, ContainerRequest, Image, TestcontainersError};
use tokio::runtime::{Builder, Handle, Runtime};

/// The module's runtime, built on the first Docker call.
fn runtime() -> Result<&'static Runtime, TestcontainersError> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    started(&RUNTIME, start)
}

/// The runtime two worker threads drive.
fn start() -> std::io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("neoc-testcontainers")
        .enable_all()
        .build()
}

/// What `start` made the first time it was asked for: the runtime, or the reason it could not start (a refusal that is
/// kept: the module does not try again).
fn started(
    cell: &'static OnceLock<Result<Runtime, String>>,
    start: fn() -> std::io::Result<Runtime>,
) -> Result<&'static Runtime, TestcontainersError> {
    cell.get_or_init(|| start().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|reason| {
            TestcontainersError::other(format!("the Docker runtime could not start: {reason}"))
        })
}

/// A running container, until it is stopped. Clones are the same container; the last one removes it.
pub(crate) struct Running<I: Image + 'static>(Arc<Owner<I>>);

impl<I: Image + 'static> Clone for Running<I> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// The container, and the runtime it was started on.
struct Owner<I: Image + 'static> {
    container: Mutex<Option<ContainerAsync<I>>>,
    runtime: &'static Runtime,
}

impl<I: Image + 'static> Owner<I> {
    fn take(&self) -> Option<ContainerAsync<I>> {
        self.container
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl<I: Image + 'static> Drop for Owner<I> {
    /// The last owner is gone with the container still there (not stopped): release it, on the module's runtime.
    fn drop(&mut self) {
        let container = self
            .container
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(container) = container {
            release(self.runtime, container);
        }
    }
}

/// Let `testcontainers` drop `container` on `runtime`: it removes the container, or leaves it when
/// `TESTCONTAINERS_COMMAND=keep`. Its drop needs a Tokio runtime and blocks on it, so the drop is made here, where
/// there is one: entered on this thread when it has none, so that the call waits for the removal; spawned onto the
/// runtime when this thread is already one of a runtime's, where blocking would stall it.
fn release<I: Image + 'static>(runtime: &'static Runtime, container: ContainerAsync<I>) {
    if Handle::try_current().is_ok() {
        runtime.spawn(async move { drop(container) });
    } else {
        let _entered = runtime.enter();
        drop(container);
    }
}

impl<I: Image + 'static> Running<I> {
    /// Stop the container, then release it: removed (or kept, under `TESTCONTAINERS_COMMAND=keep`) whether or not
    /// it stopped. Stopping a stopped one succeeds. What failed to stop is what is reported.
    pub(crate) fn stop(&self) -> Result<(), TestcontainersError> {
        let Some(container) = self.0.take() else {
            return Ok(());
        };
        let (container, stopped) = self.0.runtime.block_on(async move {
            let stopped = container.stop().await;
            (container, stopped)
        });
        release(self.0.runtime, container);
        stopped
    }
}

/// Start `request` and wait for it to be ready; the container, and the host's port that reaches each of `ports`. A
/// container that started but whose ports cannot be read is released before the failure is returned.
pub(crate) fn launch<I, R>(
    request: R,
    ports: &[u16],
) -> Result<(Running<I>, HashMap<u16, u16>), TestcontainersError>
where
    I: Image + 'static,
    R: Into<ContainerRequest<I>> + Send,
{
    let runtime = runtime()?;
    let started = runtime.block_on(async move {
        let container = request.start().await.map_err(|error| (None, error))?;
        let mut mapped = HashMap::with_capacity(ports.len());
        for &port in ports {
            match container.get_host_port_ipv4(ContainerPort::Tcp(port)).await {
                Ok(host) => {
                    mapped.insert(port, host);
                }
                Err(error) => return Err((Some(container), error)),
            }
        }
        Ok((container, mapped))
    });
    match started {
        Ok((container, mapped)) => {
            let owner = Owner {
                container: Mutex::new(Some(container)),
                runtime,
            };
            Ok((Running(Arc::new(owner)), mapped))
        }
        Err((container, error)) => {
            // a container that started is released (removed, unless kept) before the failure is returned
            if let Some(container) = container {
                release(runtime, container);
            }
            Err(error)
        }
    }
}

#[cfg(all(test, not(feature = "module")))]
#[path = "container_tests.rs"]
mod tests;
