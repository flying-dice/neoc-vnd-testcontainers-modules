//! Unit tests of the module as a whole, with Luau embedded (`cargo test --lib --no-default-features`). Everything that
//! reaches Docker reaches the mock daemon of `tests/support/docker.rs` (a loopback fixture): a test calls
//! [`daemon`] first, which makes `DOCKER_HOST` name it and refuses to go on if it names anything else. Nothing here
//! starts, stops or removes a container on a real daemon. `neoc_module::module!` adds the declarations and doc-example
//! tests (the examples start nothing).

use std::sync::{Mutex, MutexGuard, PoisonError};

use neoc_module::mlua::prelude::*;

#[path = "../tests/support/docker.rs"]
pub(crate) mod docker;

use crate::api::ContainerError;
use docker::Daemon;

/// One test at a time looks at the daemon's containers: the daemon is the process's.
static SERIAL: Mutex<()> = Mutex::new(());

/// The mock daemon, installed, and the lock that keeps other tests from changing what it holds meanwhile.
pub(crate) fn daemon() -> (&'static Daemon, MutexGuard<'static, ()>) {
    let guard = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let daemon = Daemon::install();
    // what an earlier test left (a failed one) is not this test's to find
    daemon.wait_for(10, <[docker::Container]>::is_empty);
    (daemon, guard)
}

/// A Luau state with the module as the global `testcontainers_modules`.
fn lua() -> Lua {
    let lua = neoc_module::testing::lua();
    lua.globals()
        .set(
            "testcontainers_modules",
            crate::testcontainers_modules(&lua).unwrap(),
        )
        .unwrap();
    lua
}

/// Runs `script` in a state of its own and gives the state back, so a test decides when it closes.
fn run(script: &str) -> Lua {
    let lua = lua();
    lua.load(script).exec().unwrap_or_else(|e| panic!("{e}"));
    lua
}

fn images(daemon: &Daemon) -> Vec<String> {
    daemon.containers().into_iter().map(|c| c.image).collect()
}

/// What `generic` cannot start is refused before Docker is asked anything: no daemon is needed to say so.
#[test]
fn what_generic_cannot_start_is_refused_with_its_place() {
    let refused: Vec<String> = lua()
        .load(
            r#"
            local out = {}
            for _, image in {
                {},
                { image = 42 },
                { image = "alpine", tga = "3.19" },
                { image = "alpine", ports = { 70000 } },
                { image = "alpine", ports = { http = 80 } },
                { image = "alpine", wait = { type = "nonsense" } },
                { image = "alpine", wait = { type = "seconds" } },
                { image = "alpine", wait = { type = "log", message = "ready" } },
                "alpine",
            } do
                local ok, err = pcall(testcontainers_modules.generic, image)
                assert(not ok, "accepted")
                table.insert(out, tostring(err))
            end
            return out
            "#,
        )
        .eval()
        .unwrap();
    let place = "testcontainers_modules.generic: argument #1 'image'";
    for reason in &refused {
        assert!(reason.contains(place), "{reason}");
    }
    assert!(refused[0].contains("image"), "{}", refused[0]);
    assert!(refused[2].contains("unknown field `tga`"), "{}", refused[2]);
    assert!(refused[3].contains("ports[1]"), "{}", refused[3]);
    assert!(
        refused[5].contains("`type` must be one of"),
        "{}",
        refused[5]
    );
    assert!(
        refused[7].contains("`type` must be one of"),
        "{}",
        refused[7]
    );
}

/// The error a script gets: its kinds, its fields and what `tostring` says.
#[test]
fn a_container_error_is_a_typed_table() {
    let lua = lua();
    let op = "testcontainers_modules.generic";
    let docker = ContainerError::Docker {
        reason: "no daemon".to_owned(),
    };
    lua.globals()
        .set("docker", mlua_ir_error(&docker, &lua, op))
        .unwrap();
    let unexposed = ContainerError::NotExposed { port: 1234 };
    lua.globals()
        .set("unexposed", mlua_ir_error(&unexposed, &lua, op))
        .unwrap();
    let (kind, reason, text, port): (String, String, String, u16) = lua
        .load("return docker.kind, docker.reason, tostring(unexposed), unexposed.port")
        .eval()
        .unwrap();
    assert_eq!(
        (kind.as_str(), reason.as_str(), port),
        ("docker", "no daemon", 1234)
    );
    assert_eq!(
        text,
        "testcontainers_modules.generic: not_exposed: port 1234 was not exposed at start"
    );
}

fn mlua_ir_error(error: &ContainerError, lua: &Lua, op: &'static str) -> LuaValue {
    neoc_module::mlua_ir::error_value(error, lua, op).unwrap()
}

/// What `testcontainers` says, as the kinds a script tells apart.
#[test]
fn testcontainers_errors_become_the_kind_that_says_what_to_do() {
    use containers::testcontainers::TestcontainersError;
    use containers::testcontainers::core::ContainerPort;
    use containers::testcontainers::core::error::WaitContainerError;

    let docker = ContainerError::from(TestcontainersError::from(
        containers::testcontainers::core::client::ClientError::InvalidDockerHost(
            "nowhere".to_owned(),
        ),
    ));
    assert!(matches!(&docker, ContainerError::Docker { reason } if reason.contains("nowhere")));

    let not_ready = ContainerError::from(TestcontainersError::from(
        WaitContainerError::StartupTimeout,
    ));
    assert!(
        matches!(not_ready, ContainerError::NotReady { .. }),
        "{not_ready:?}"
    );

    for port in [
        ContainerPort::Tcp(80),
        ContainerPort::Udp(80),
        ContainerPort::Sctp(80),
    ] {
        let unexposed = ContainerError::from(TestcontainersError::PortNotExposed {
            id: "c".to_owned(),
            port,
        });
        assert_eq!(unexposed, ContainerError::NotExposed { port: 80 });
    }

    let other = ContainerError::from(TestcontainersError::other("something else"));
    assert_eq!(
        other,
        ContainerError::Other {
            reason: "other error: something else".to_owned()
        }
    );
}

/// A command and an environment of the script's reach the container; a port it was not started with raises
/// `not_exposed`; stopping removes it, and stopping a stopped one succeeds.
#[test]
fn generic_containers_carry_the_spec_and_stop() {
    let (daemon, _serial) = daemon();
    run(r#"
        local alpine, err = testcontainers_modules.generic({
            image = "alpine",
            tag = "3.19",
            cmd = { "sleep", "60" },
            env = { FOO = "bar" },
        })
        assert(err == nil, tostring(err))
        assert(alpine:host() == "127.0.0.1")
        local ok, unexposed = pcall(function() return alpine:port(1234) end)
        assert(not ok and tostring(unexposed):find("not_exposed: port 1234 was not exposed", 1, true), tostring(unexposed))
        assert(alpine:stop() == true)
        assert(alpine:stop() == true, "stopping a stopped container succeeds")
    "#);
    let created = daemon.created();
    let alpine = created.last().expect("the container was created");
    assert_eq!(alpine.image, "alpine:3.19");
    assert!(
        alpine.env.contains(&"FOO=bar".to_owned()),
        "{:?}",
        alpine.env
    );
    assert_eq!(alpine.cmd, ["sleep", "60"]);
    assert!(daemon.containers().is_empty(), "stop removes the container");
    let requests = daemon.requests();
    assert!(requests.iter().any(|r| r == "POST /containers/create"));
    assert!(requests.iter().any(|r| r == "POST /containers/:id/stop"));
    assert!(requests.iter().any(|r| r == "DELETE /containers/:id"));
}

/// An image the daemon does not have is pulled, once, and the create goes through again.
#[test]
fn an_image_the_daemon_lacks_is_pulled_once() {
    let (daemon, _serial) = daemon();
    let before = daemon.requests().len();
    run(r#"
        for _ = 1, 2 do
            local box = assert(testcontainers_modules.generic({ image = "busybox-pulled-once", tag = "1" }))
            assert(box:stop())
        end
    "#);
    let calls: Vec<String> = daemon.requests().split_off(before);
    let pulls = calls.iter().filter(|c| *c == "POST /images/create").count();
    let creates = calls
        .iter()
        .filter(|c| *c == "POST /containers/create")
        .count();
    assert_eq!((pulls, creates), (1, 3), "{calls:?}");
}

/// Every kind of `wait` is waited for as the image answers it, and the published port is the daemon's own.
#[test]
fn every_kind_of_wait_is_waited_for_and_ports_are_the_daemons() {
    let (daemon, _serial) = daemon();
    run(r#"
        local waits = {
            { image = "redis", tag = "7-alpine", ports = { 6379 }, wait = { type = "stdout", message = "Ready to accept connections" } },
            { image = "nginx", tag = "1.27-alpine", ports = { 80, 443 }, wait = { type = "stderr", message = "start worker processes" } },
            { image = "alpine", wait = { type = "seconds", seconds = 0 } },
            { image = "healthy-app", wait = { type = "healthcheck" } },
            { image = "alpine" },
        }
        for _, spec in waits do
            local container = assert(testcontainers_modules.generic(spec))
            for _, port in spec.ports or {} do
                local host_port = container:port(port)
                assert(type(host_port) == "number" and host_port >= 41000, tostring(host_port))
            end
            assert(container:stop())
        end
    "#);
    assert!(daemon.containers().is_empty());
}

/// A container is as ready as what it was asked to wait for says; a container that is not, is removed, and the failure
/// is `not_ready`.
#[test]
fn a_wait_that_does_not_happen_is_not_ready_and_leaves_nothing_behind() {
    let (daemon, _serial) = daemon();
    run(r#"
        local cases = {
            { image = "exits-at-once", wait = { type = "stdout", message = "never" } },
            { image = "alpine", wait = { type = "stdout", message = "never written" } },
            { image = "sick-app", wait = { type = "healthcheck" } },
            { image = "no-health-app", wait = { type = "healthcheck" } },
        }
        for _, spec in cases do
            local container, err = testcontainers_modules.generic(spec)
            assert(container == nil, spec.image)
            assert(err.kind == "not_ready" and err.op == "testcontainers_modules.generic", tostring(err))
            assert(err.reason ~= "" and tostring(err):find("not_ready: ", 1, true), tostring(err))
        end
    "#);
    // each of those was created, and the module removed it when the wait failed
    assert!(daemon.created().len() >= 4);
    assert!(
        daemon.wait_for(10, <[docker::Container]>::is_empty),
        "{:?}",
        daemon.containers()
    );
}

/// What Docker says no to is `docker`, typed, whether it is an answer or no answer at all.
#[test]
fn what_docker_refuses_is_a_typed_docker_error() {
    let (daemon, _serial) = daemon();
    run(r#"
        for _, image in { "neoc-no-such-image", "refuses-create", "drops-connection" } do
            local none, err = testcontainers_modules.generic({ image = image, tag = "0.0.0" })
            assert(none == nil and err ~= nil, image)
            assert(err.kind == "docker" and err.op == "testcontainers_modules.generic", tostring(err))
            assert(#err.message > 0)
        end
    "#);
    assert!(daemon.containers().is_empty());
}

/// A port the daemon did not publish is `not_exposed`, with the port, and its container is removed.
#[test]
fn a_port_the_daemon_did_not_publish_is_not_exposed() {
    let (daemon, _serial) = daemon();
    run(r#"
        local none, err = testcontainers_modules.generic({ image = "unpublished", ports = { 8080 } })
        assert(none == nil)
        assert(err.kind == "not_exposed" and err.port == 8080, tostring(err))
    "#);
    assert!(
        daemon
            .created()
            .iter()
            .any(|c| c.image == "unpublished:latest")
    );
    assert!(
        daemon.containers().is_empty(),
        "a container whose ports cannot be read is removed"
    );
}

/// A container the daemon will not stop is still removed, and what the daemon said is what the script is told.
#[test]
fn a_container_that_will_not_stop_is_removed_and_the_failure_reported() {
    let (daemon, _serial) = daemon();
    run(r#"
        local stubborn = assert(testcontainers_modules.generic({ image = "stubborn" }))
        local ok, err = stubborn:stop()
        assert(ok == nil and err.kind == "docker", tostring(err))
        assert(stubborn:stop() == true, "what was removed is stopped")
    "#);
    assert!(daemon.containers().is_empty());
}

/// The typed shortcuts: the image each one names, its URL, host and port, and stopping.
#[test]
fn mysql_and_postgres_containers_have_their_urls() {
    let (daemon, _serial) = daemon();
    run(r#"
        local mysql = assert(testcontainers_modules.mysql())
        assert(mysql:host() == "127.0.0.1" and mysql:port() >= 41000)
        assert(mysql:url() == "mysql://root@127.0.0.1:" .. mysql:port() .. "/test")
        local postgres = assert(testcontainers_modules.postgres())
        assert(postgres:host() == "127.0.0.1" and postgres:port() >= 41000 and postgres:port() ~= mysql:port())
        assert(postgres:url() == "postgres://postgres:postgres@127.0.0.1:" .. postgres:port() .. "/postgres")
        assert(mysql:stop() == true and mysql:stop() == true)
        assert(postgres:stop() == true)
    "#);
    let created = daemon.created();
    let started: Vec<&str> = created
        .iter()
        .rev()
        .take(2)
        .map(|c| c.image.as_str())
        .collect();
    assert_eq!(started, ["postgres:11-alpine", "mysql:8.1"]);
    assert!(daemon.containers().is_empty());
}

/// Every kind of container is removed when the script's handle to it is collected.
#[test]
fn a_container_is_removed_when_its_handle_is_collected() {
    let (daemon, _serial) = daemon();
    let lua = run(r#"
        mysql = assert(testcontainers_modules.mysql())
        postgres = assert(testcontainers_modules.postgres())
        generic = assert(testcontainers_modules.generic({ image = "alpine" }))
    "#);
    assert_eq!(images(daemon).len(), 3, "{:?}", daemon.containers());
    lua.load("mysql = nil postgres = nil generic = nil")
        .exec()
        .unwrap();
    lua.gc_collect().unwrap();
    lua.gc_collect().unwrap();
    assert!(
        daemon.containers().is_empty(),
        "collecting the handles removed the containers: {:?}",
        daemon.containers()
    );
}

/// A container that is never stopped and never collected is removed when the Lua state closes.
#[test]
fn a_container_is_removed_when_the_lua_state_closes() {
    let (daemon, _serial) = daemon();
    let lua = run(r#"container = assert(testcontainers_modules.generic({ image = "alpine" }))"#);
    assert_eq!(daemon.containers().len(), 1);
    drop(lua);
    assert!(daemon.containers().is_empty(), "{:?}", daemon.containers());
}

/// The container goes with its last owner, not with the first handle a script lets go of.
#[test]
fn a_container_outlives_every_handle_but_the_last() {
    let (daemon, _serial) = daemon();
    let lua = run(r#"
        first = assert(testcontainers_modules.generic({ image = "alpine" }))
        second = first
    "#);
    lua.load("first = nil").exec().unwrap();
    lua.gc_collect().unwrap();
    lua.gc_collect().unwrap();
    assert_eq!(daemon.containers().len(), 1, "a handle is still held");
    lua.load("assert(second:stop())").exec().unwrap();
    assert!(daemon.containers().is_empty());
}

/// A handle kept in a local that functions close over (as a script's are) is removed when the Lua state closes too,
/// after the first handle was let go of and the garbage collected.
#[test]
fn a_handle_kept_in_an_upvalue_is_removed_when_the_lua_state_closes() {
    let (daemon, _serial) = daemon();
    let lua = run(r#"
        local it, second
        local function start() it = assert(testcontainers_modules.generic({ image = "alpine" })) end
        local function release() it = nil collectgarbage("collect") collectgarbage("collect") end
        local function keep_second() second = it release() end
        start()
        keep_second()
        assert(second ~= nil)
    "#);
    assert_eq!(daemon.containers().len(), 1);
    drop(lua);
    assert!(daemon.containers().is_empty(), "{:?}", daemon.containers());
}
