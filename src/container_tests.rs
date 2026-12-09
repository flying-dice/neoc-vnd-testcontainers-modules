//! Unit tests of the runtime and of who owns a container, against the mock daemon (`tests/support/docker.rs`).

use std::sync::OnceLock;

use containers::testcontainers::GenericImage;
use tokio::runtime::Runtime;

use super::{Running, launch, runtime, started};
use crate::tests::daemon;

fn alpine() -> Running<GenericImage> {
    let (running, ports) = launch(GenericImage::new("alpine", "latest"), &[]).unwrap();
    assert!(ports.is_empty());
    running
}

/// A runtime that cannot start is a refusal that is kept: `Other`, with the reason, and no second try.
#[test]
fn a_runtime_that_cannot_start_is_reported_and_not_tried_again() {
    static CELL: OnceLock<Result<Runtime, String>> = OnceLock::new();
    fn refuses() -> std::io::Result<Runtime> {
        Err(std::io::Error::other("no threads"))
    }
    fn would_start() -> std::io::Result<Runtime> {
        panic!("asked again")
    }
    let Err(error) = started(&CELL, refuses) else {
        panic!("a refusal")
    };
    assert_eq!(
        error.to_string(),
        "other error: the Docker runtime could not start: no threads"
    );
    assert!(started(&CELL, would_start).is_err());
    assert!(runtime().is_ok(), "the module's own runtime starts");
}

/// The last owner removes the container, and not before: the first of two clones going changes nothing.
#[test]
fn the_last_owner_removes_the_container() {
    let (daemon, _serial) = daemon();
    let running = alpine();
    let clone = running.clone();
    assert_eq!(daemon.containers().len(), 1);
    drop(running);
    assert_eq!(daemon.containers().len(), 1, "a clone is still held");
    drop(clone);
    assert!(
        daemon.containers().is_empty(),
        "the last owner removed it before it returned"
    );
}

/// A handle dropped on one of the module's own threads (where blocking would stall the runtime) is removed by the
/// runtime without waiting.
#[test]
fn an_owner_dropped_on_the_runtime_is_removed_by_the_runtime() {
    let (daemon, _serial) = daemon();
    let running = alpine();
    runtime().unwrap().block_on(async move { drop(running) });
    assert!(daemon.wait_for(10, <[crate::tests::docker::Container]>::is_empty));
}

/// `stop` takes the container: the owners that are left have nothing to remove, and stopping again succeeds.
#[test]
fn stop_takes_the_container_from_every_owner() {
    let (daemon, _serial) = daemon();
    let running = alpine();
    let clone = running.clone();
    running.stop().unwrap();
    assert!(daemon.containers().is_empty());
    clone.stop().unwrap();
    drop(running);
    drop(clone);
    let removals = daemon
        .requests()
        .iter()
        .filter(|r| *r == "DELETE /containers/:id")
        .count();
    assert!(removals >= 1);
}
