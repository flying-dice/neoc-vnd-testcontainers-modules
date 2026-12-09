//! A disposable Docker Engine API daemon on a loopback port: the fixture every test of this module runs against, in
//! place of a real daemon. Nothing here touches the machine's Docker: `testcontainers` reaches it because
//! `DOCKER_HOST` names it (`Daemon::install`), and a test that has not installed it must not start a container.
//!
//! The environment that makes it so is set **before the test process starts**, by the `[env]` table of
//! `.cargo/config.toml` (`force`d over whatever the machine has): `DOCKER_HOST` (this daemon's loopback port),
//! `DOCKER_AUTH_CONFIG` (`{}`: no registry credentials, so no credential helper is asked), `DOCKER_CONFIG` and
//! `DOCKER_CERT_PATH` (private folders under the crate), `DOCKER_TLS_VERIFY` (`0`) and `TESTCONTAINERS_COMMAND`
//! (`remove`). The fixture only reads that environment, from the threaded test harness, and refuses to go on unless
//! every one of them is as above: it never writes the environment and never reads a personal Docker configuration.
//!
//! It answers the calls `testcontainers` makes to start, wait for, inspect, stop and remove a container and to pull
//! an image, over HTTP/1.1 with keep-alive, as the Engine API does, and keeps what it was asked to do so a test can
//! say what the module did: [`Daemon::containers`] (what exists now), [`Daemon::created`] (what was ever created) and
//! [`Daemon::requests`] (every call, `METHOD /path`).
//!
//! What a container does is decided by its image's name, so a scenario picks its behaviour by the image it asks for:
//!
//! | image (repository part)        | behaviour |
//! |--------------------------------|-----------|
//! | `mysql`                        | logs what MySQL's ready conditions wait for; publishes 3306 |
//! | `postgres`                     | logs what Postgres's ready conditions wait for; publishes 5432 |
//! | `redis`                        | writes `Ready to accept connections` to stdout |
//! | `nginx`                        | writes `start worker processes` to stderr |
//! | `exits-at-once`                | exits with status 3 before it logs anything |
//! | `healthy-app`, `sick-app`      | a health check that reports `healthy`, `unhealthy` |
//! | `no-health-app`                | no health check at all |
//! | `unpublished`                  | publishes none of the ports it was asked to |
//! | `refuses-create`               | the daemon answers the create with a 500 |
//! | `drops-connection`             | the daemon closes the connection on the create |
//! | `stubborn`                     | refuses to stop (500); removing it still works |
//! | `neoc-no-such-image`           | not in any registry: the pull fails with a 404 |
//! | anything else                  | starts, stays running, writes nothing |
//!
//! An image is pulled once: its first create is a 404, as for an image the daemon does not have, then the pull, then
//! the create again.

// Each test crate uses the part of the fixture it needs.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// A container the daemon holds, or held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    /// `name:tag`, as the create asked for it.
    pub image: String,
    /// `NAME=value`, as the create gave them.
    pub env: Vec<String>,
    pub cmd: Vec<String>,
    /// The container ports asked to be published, as `80/tcp`.
    pub exposed: Vec<String>,
    /// The host port each of `exposed` is published on.
    pub published: BTreeMap<String, u16>,
    pub running: bool,
}

#[derive(Default)]
struct State {
    containers: BTreeMap<String, Container>,
    created: Vec<Container>,
    pulled: BTreeSet<String>,
    requests: Vec<String>,
    next: u32,
}

/// The daemon: a listener thread that lives as long as the process.
pub struct Daemon {
    port: u16,
    state: Arc<Mutex<State>>,
}

/// The first host port the daemon publishes a container's ports on.
static NEXT_PORT: AtomicU16 = AtomicU16::new(41000);

impl Daemon {
    /// Starts a daemon on a free loopback port.
    pub fn start() -> Daemon {
        Daemon::start_on(0)
    }

    /// Starts a daemon on the loopback `port` (0: any free one).
    pub fn start_on(port: u16) -> Daemon {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .unwrap_or_else(|error| panic!("the mock daemon binds loopback port {port}: {error}"));
        let port = listener.local_addr().expect("address").port();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = Arc::clone(&shared);
                thread::spawn(move || serve(stream, &state));
            }
        });
        Daemon { port, state }
    }

    /// The one daemon of this process, started on first use on the port `DOCKER_HOST` names, and what every test that
    /// reaches Docker calls first. It refuses to go on unless the process was started with the isolated environment
    /// described above (see [`isolated_port`]), so a test can never reach a daemon that is not this one, nor read a
    /// Docker configuration of the machine's. It does not write the environment.
    pub fn install() -> &'static Daemon {
        static DAEMON: OnceLock<Daemon> = OnceLock::new();
        let port = isolated_port();
        let daemon = DAEMON.get_or_init(|| Daemon::start_on(port));
        assert_eq!(
            daemon.port, port,
            "DOCKER_HOST changed under the mock daemon"
        );
        daemon
    }

    /// `tcp://127.0.0.1:<port>`: what `DOCKER_HOST` names.
    pub fn host(&self) -> String {
        format!("tcp://127.0.0.1:{}", self.port)
    }

    /// The containers that exist now (created and not removed).
    pub fn containers(&self) -> Vec<Container> {
        self.lock().containers.values().cloned().collect()
    }

    /// Every container ever created, as it was when it was created.
    pub fn created(&self) -> Vec<Container> {
        self.lock().created.clone()
    }

    /// Every call the daemon answered, as `METHOD /path` (without the API version and the query).
    pub fn requests(&self) -> Vec<String> {
        self.lock().requests.clone()
    }

    /// Waits up to `seconds` for `done` to hold of the containers that exist.
    pub fn wait_for(&self, seconds: u64, done: impl Fn(&[Container]) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            if done(&self.containers()) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The loopback port `DOCKER_HOST` names, after checking that the rest of the process's environment is the isolated one
/// `.cargo/config.toml` sets: no registry credentials (`DOCKER_AUTH_CONFIG` is `{}`), a Docker configuration and
/// certificate folder of the fixture's own (under this crate, with no `config.json` in them), no TLS, and containers
/// removed. Panics, saying which, when any is not: run the tests with `cargo` from this crate's folder.
fn isolated_port() -> u16 {
    let var = |name: &str| std::env::var(name).ok();
    let host = var("DOCKER_HOST").unwrap_or_default();
    let port = host
        .strip_prefix("tcp://127.0.0.1:")
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or_else(|| {
            panic!("DOCKER_HOST is {host:?}, not a tcp://127.0.0.1:<port> fixture address: run the tests with cargo from this crate's folder (.cargo/config.toml [env])")
        });
    assert_eq!(
        var("DOCKER_AUTH_CONFIG").as_deref(),
        Some("{}"),
        "DOCKER_AUTH_CONFIG is not the synthetic `{{}}`: refusing to read registry credentials"
    );
    assert!(
        matches!(var("DOCKER_TLS_VERIFY").as_deref(), None | Some("" | "0")),
        "DOCKER_TLS_VERIFY is on: the mock daemon speaks plain HTTP"
    );
    assert_eq!(
        var("TESTCONTAINERS_COMMAND").as_deref(),
        Some("remove"),
        "TESTCONTAINERS_COMMAND is not `remove`: the tests assert on removal"
    );
    let manifest = std::path::PathBuf::from(var("CARGO_MANIFEST_DIR").unwrap_or_default());
    for name in ["DOCKER_CONFIG", "DOCKER_CERT_PATH"] {
        let path = std::path::PathBuf::from(var(name).unwrap_or_default());
        assert!(
            !path.as_os_str().is_empty() && path.starts_with(&manifest),
            "{name} is {path:?}, not a private folder under {manifest:?}"
        );
        assert!(
            !path.join("config.json").exists(),
            "{name} holds a config.json: {path:?}"
        );
    }
    port
}

// ---------------------------------------------------------------- HTTP

struct Request {
    method: String,
    /// The path without the `/v1.NN` prefix.
    path: String,
    query: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

enum Reply {
    /// A status, a content type and a body.
    Body(u16, &'static str, Vec<u8>),
    /// Close the connection without answering.
    Drop,
}

fn json_reply(status: u16, value: &Value) -> Reply {
    Reply::Body(status, "application/json", value.to_string().into_bytes())
}

fn message(status: u16, text: &str) -> Reply {
    json_reply(status, &json!({ "message": text }))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match bytes[at] {
            b'%' if hex(at + 1).is_some() && hex(at + 2).is_some() => {
                out.push((hex(at + 1).unwrap() * 16 + hex(at + 2).unwrap()) as u8);
                at += 3;
            }
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.split("\r\n");
    let mut start = lines.next()?.split(' ');
    let method = start.next()?.to_owned();
    let target = start.next()?;
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body).ok()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    // `/v1.47/containers/create`: the API version is not part of the route
    let path = match path
        .strip_prefix("/v")
        .and_then(|rest| rest.split_once('/'))
    {
        Some((version, rest)) if version.chars().all(|c| c.is_ascii_digit() || c == '.') => {
            format!("/{rest}")
        }
        _ => path.to_owned(),
    };
    let query = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect();
    Some(Request {
        method,
        path,
        query,
        body,
    })
}

fn write_reply(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nServer: neoc-mock-docker\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    while let Some(request) = read_request(&mut stream) {
        let reply = route(&request, state);
        match reply {
            Reply::Body(status, content_type, body) => {
                if write_reply(&mut stream, status, content_type, &body).is_err() {
                    return;
                }
            }
            Reply::Drop => return,
        }
    }
}

// ---------------------------------------------------------------- behaviour

/// The repository part of `name:tag`, which picks a container's behaviour.
fn repository(image: &str) -> &str {
    let name = image.rsplit('/').next().unwrap_or(image);
    name.split(':').next().unwrap_or(name)
}

/// What an image logs once it is up: `(stream, line)`, stream 1 for stdout and 2 for stderr.
fn logs_of(image: &str) -> Vec<(u8, &'static str)> {
    match repository(image) {
        "mysql" => vec![
            (
                2,
                "[Server] X Plugin ready for connections. Bind-address: '::' port: 33060",
            ),
            (
                2,
                "[Server] /usr/sbin/mysqld: ready for connections. Version: '8.1.0'  port: 3306",
            ),
        ],
        "postgres" => vec![
            (2, "LOG:  database system is ready to accept connections"),
            (1, "LOG:  database system is ready to accept connections"),
        ],
        "redis" => vec![(1, "Ready to accept connections tcp")],
        "nginx" => vec![(2, "[notice] 1#1: start worker processes")],
        _ => Vec::new(),
    }
}

/// The ports an image publishes whether or not the create asked for them.
fn image_ports(image: &str) -> &'static [&'static str] {
    match repository(image) {
        "mysql" => &["3306/tcp"],
        "postgres" => &["5432/tcp"],
        _ => &[],
    }
}

/// `"80/tcp"` forms of the ports in a create's `ExposedPorts`, which is a list of them or an object keyed by them.
fn exposed(config: &Value) -> Vec<String> {
    match &config["ExposedPorts"] {
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Value::Object(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn frames(logs: &[(u8, &str)], stdout: bool, stderr: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (stream, line) in logs {
        if (*stream == 1 && !stdout) || (*stream == 2 && !stderr) {
            continue;
        }
        let text = format!("{line}\n");
        out.extend_from_slice(&[*stream, 0, 0, 0]);
        out.extend_from_slice(
            &u32::try_from(text.len())
                .expect("a short line")
                .to_be_bytes(),
        );
        out.extend_from_slice(text.as_bytes());
    }
    out
}

fn route(request: &Request, state: &Mutex<State>) -> Reply {
    let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
    let state = &mut *guard;
    let segments: Vec<&str> = request.path.trim_matches('/').split('/').collect();
    // the call as recorded: container ids are not part of what a test asserts on
    let recorded = match segments.as_slice() {
        ["containers", id, rest @ ..] if *id != "create" => {
            format!(
                "{} /containers/:id{}",
                request.method,
                rest.iter().map(|s| format!("/{s}")).collect::<String>()
            )
        }
        _ => format!("{} {}", request.method, request.path),
    };
    state.requests.push(recorded);
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", ["_ping"]) => Reply::Body(200, "text/plain", b"OK".to_vec()),
        ("GET", ["version"]) => {
            json_reply(200, &json!({ "Version": "mock", "ApiVersion": "1.47" }))
        }
        ("POST", ["images", "create"]) => pull(request, state),
        ("POST", ["containers", "create"]) => create(request, state),
        ("POST", ["containers", id, "start"]) => match state.containers.get_mut(*id) {
            None => message(404, "No such container"),
            Some(container) => {
                container.running = repository(&container.image) != "exits-at-once";
                Reply::Body(204, "text/plain", Vec::new())
            }
        },
        ("GET", ["containers", id, "json"]) => match state.containers.get(*id) {
            None => message(404, "No such container"),
            Some(container) => json_reply(200, &inspect(container)),
        },
        ("GET", ["containers", id, "logs"]) => match state.containers.get(*id) {
            None => message(404, "No such container"),
            Some(container) => {
                let wants = |name: &str| {
                    request.param(name) != Some("false") && request.param(name) != Some("0")
                };
                let body = frames(&logs_of(&container.image), wants("stdout"), wants("stderr"));
                Reply::Body(200, "application/vnd.docker.multiplexed-stream", body)
            }
        },
        ("POST", ["containers", id, "stop"]) => match state.containers.get_mut(*id) {
            None => message(404, "No such container"),
            Some(container) if repository(&container.image) == "stubborn" => {
                message(500, "cannot stop container: it ignores the signal")
            }
            Some(container) => {
                container.running = false;
                Reply::Body(204, "text/plain", Vec::new())
            }
        },
        ("DELETE", ["containers", id]) => match state.containers.remove(*id) {
            None => message(404, "No such container"),
            Some(_) => Reply::Body(204, "text/plain", Vec::new()),
        },
        _ => message(
            404,
            &format!(
                "mock daemon: no route for {} {}",
                request.method, request.path
            ),
        ),
    }
}

fn pull(request: &Request, state: &mut State) -> Reply {
    let image = request.param("fromImage").unwrap_or_default();
    let tag = request.param("tag").unwrap_or("latest");
    if repository(image) == "neoc-no-such-image" {
        return message(
            404,
            &format!("pull access denied for {image}, repository does not exist"),
        );
    }
    state.pulled.insert(format!("{image}:{tag}"));
    state.pulled.insert(image.to_owned());
    let lines = [
        json!({ "status": format!("Pulling from {image}") }),
        json!({ "status": "Download complete" }),
    ];
    let body: String = lines.iter().map(|line| format!("{line}\r\n")).collect();
    Reply::Body(200, "application/json", body.into_bytes())
}

fn create(request: &Request, state: &mut State) -> Reply {
    let config = request.json();
    let image = config["Image"].as_str().unwrap_or_default().to_owned();
    match repository(&image) {
        "refuses-create" => return message(500, "the daemon refuses to create this container"),
        "drops-connection" => return Reply::Drop,
        _ => {}
    }
    // an image the daemon has not pulled is a 404, which is what makes the client pull it
    if !state.pulled.contains(&image) {
        return message(404, &format!("No such image: {image}"));
    }
    state.next += 1;
    let id = format!(
        "{:064x}",
        u64::from(state.next).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    );
    let mut ports = exposed(&config);
    for port in image_ports(&image) {
        if !ports.iter().any(|p| p == port) {
            ports.push((*port).to_owned());
        }
    }
    let published = ports
        .iter()
        .map(|port| (port.clone(), NEXT_PORT.fetch_add(1, Ordering::Relaxed)))
        .collect();
    let container = Container {
        id: id.clone(),
        image,
        env: strings(&config["Env"]),
        cmd: strings(&config["Cmd"]),
        exposed: ports,
        published,
        running: false,
    };
    state.created.push(container.clone());
    state.containers.insert(id.clone(), container);
    json_reply(201, &json!({ "Id": id, "Warnings": [] }))
}

fn inspect(container: &Container) -> Value {
    let repository = repository(&container.image);
    let mut state = json!({
        "Status": if container.running { "running" } else { "exited" },
        "Running": container.running,
        "ExitCode": if repository == "exits-at-once" { 3 } else { 0 },
    });
    match repository {
        "healthy-app" => state["Health"] = json!({ "Status": "healthy" }),
        "sick-app" => state["Health"] = json!({ "Status": "unhealthy" }),
        _ => {}
    }
    let mut ports = serde_json::Map::new();
    if repository != "unpublished" {
        for (port, host) in &container.published {
            ports.insert(
                port.clone(),
                json!([{ "HostIp": "0.0.0.0", "HostPort": host.to_string() }]),
            );
        }
    }
    json!({
        "Id": container.id,
        "Name": "/mock",
        "Image": container.image,
        "State": state,
        "NetworkSettings": {
            "Ports": ports,
            "IPAddress": "172.17.0.2",
            "Networks": { "bridge": { "IPAddress": "172.17.0.2", "Gateway": "172.17.0.1" } },
        },
    })
}
