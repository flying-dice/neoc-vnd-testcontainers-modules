//! The executable spec: the Gherkin features in `features/`, plus the standard ones neoc-module-spec ships (require,
//! types, performance), run against the built module as a black box by the neoc module kit (`neoc-kit spec`).
//!
//! Every container a scenario starts is started on a mock Docker daemon this file starts (`support/docker.rs`: a
//! loopback port that `DOCKER_HOST` names for every neoc process of the run). Nothing here reaches the machine's
//! Docker daemon, and a scenario that gets as far as Docker cannot reach any other.
//!
//! A scenario is told as steps that each add to one Luau script, which runs in neoc when the first `Then` is reached
//! and prints what happened as facts; the `Then` steps judge the facts, and what the daemon was asked and holds.

use cucumber::{given, then, when};
use neoc_module_spec::{Spec, run_script};

#[path = "support/docker.rs"]
mod docker;

use docker::{Container, Daemon};

/// What the script does, in the order the steps said it.
#[derive(Default)]
struct Story {
    body: Vec<String>,
    run: Option<Run>,
}

/// What a run of the script left: what it said, and what the daemon was asked and held at its end.
struct Run {
    facts: Vec<(String, String)>,
    requests: Vec<String>,
    created: Vec<Container>,
    held: Vec<Container>,
}

impl Run {
    /// Every value said under `key`.
    fn all(&self, key: &str) -> Vec<&str> {
        self.facts
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn one(&self, key: &str) -> &str {
        let values = self.all(key);
        assert_eq!(
            values.len(),
            1,
            "expected one fact {key}, got {:?} of {:?}",
            values,
            self.facts
        );
        values[0]
    }
}

/// Luau every scenario's script starts with: the module, and what it says.
const PRELUDE: &str = r#"
local testcontainers_modules = require("testcontainers_modules")
local function oneline(text) return (string.gsub(tostring(text), "%s+", " ")) end
local function fact(key, value) print("fact\t" .. key .. "\t" .. oneline(value)) end
local it, second
-- what a start gave: the container (kept as `it`), or the error
local function started(container, err)
    if container == nil then
        fact("started", false)
        fact("error.kind", err.kind)
        fact("error.op", err.op)
        fact("error.message", err.message)
        if err.port ~= nil then fact("error.port", err.port) end
    else
        it = container
        fact("started", true)
        fact("host", it:host())
    end
end
local function start(spec)
    local ok, container, err = pcall(testcontainers_modules.generic, spec)
    if not ok then
        fact("started", false)
        fact("refused", container)
        return
    end
    started(container, err)
    if it ~= nil and type(spec.ports) == "table" then
        for _, port in spec.ports do fact("port." .. tostring(port), it:port(port)) end
    end
end
local function typed(container, err)
    started(container, err)
    if it ~= nil then
        fact("port", it:port())
        fact("url", it:url())
    end
end
local function stop(key)
    local ok, err = (it or second):stop()
    fact(key .. ".ok", ok)
    if err ~= nil then fact(key .. ".error.kind", err.kind) end
end
local function ask(port)
    local ok, value = pcall(function() return it:port(port) end)
    fact(ok and ("asked." .. tostring(port)) or "asked.raised", value)
end
-- NeoC strips collectgarbage from user Luau, so a handle is only let go of here; its removal is judged at teardown
local function release()
    it = nil
end
local function keep_second()
    second = it
    release()
end
"#;

fn story(world: &mut Spec) -> &mut Story {
    world.state::<Story>()
}

fn add(world: &mut Spec, statement: String) {
    let story = story(world);
    assert!(
        story.run.is_none(),
        "a step that does something comes before the steps that judge it"
    );
    story.body.push(statement);
}

/// Runs the scenario's script once, on the mock daemon, and keeps what it left.
fn run(world: &mut Spec) -> &Run {
    if story(world).run.is_none() {
        let body = story(world).body.join(
            "
",
        );
        let run = execute(&body);
        story(world).run = Some(run);
    }
    story(world).run.as_ref().expect("the script ran")
}

fn execute(body: &str) -> Run {
    let daemon = Daemon::install();
    let (requests_before, created_before) = (daemon.requests().len(), daemon.created().len());
    let output = run_script(&format!(
        "{PRELUDE}
{body}
"
    ));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "neoc failed: {}
{stdout}
--- script ---
{body}",
        String::from_utf8_lossy(&output.stderr)
    );
    let facts = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("fact\t"))
        .filter_map(|line| line.split_once('\t'))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    Run {
        facts,
        requests: daemon.requests().split_off(requests_before),
        created: daemon.created().split_off(created_before),
        held: daemon.containers(),
    }
}

// ---------------------------------------------------------------- doing

#[given(regex = r"^a container started from (.+)$")]
#[when(regex = r"^I start a container from (.+)$")]
fn start_from(world: &mut Spec, spec: String) {
    add(world, format!("start({spec})"));
}

#[given(regex = r"^a MySQL container$")]
#[when(regex = r"^I start a MySQL container$")]
fn start_mysql(world: &mut Spec) {
    add(world, "typed(testcontainers_modules.mysql())".to_owned());
}

#[given(regex = r"^a Postgres container$")]
#[when(regex = r"^I start a Postgres container$")]
fn start_postgres(world: &mut Spec) {
    add(world, "typed(testcontainers_modules.postgres())".to_owned());
}

#[given(regex = r"^I stop it$")]
#[when(regex = r"^I stop it$")]
fn stop(world: &mut Spec) {
    add(world, r#"stop("stop")"#.to_owned());
}

#[given(regex = r"^I stop it again$")]
#[when(regex = r"^I stop it again$")]
fn stop_again(world: &mut Spec) {
    add(world, r#"stop("again")"#.to_owned());
}

#[given(regex = r"^I ask it for port (\d+)$")]
#[when(regex = r"^I ask it for port (\d+)$")]
fn ask_port(world: &mut Spec, port: u16) {
    add(world, format!("ask({port})"));
}

#[given(regex = r"^I let go of it$")]
#[when(regex = r"^I let go of it$")]
fn let_go(world: &mut Spec) {
    add(world, "release()".to_owned());
}

#[given(regex = r"^I keep a second handle and let go of the first$")]
#[when(regex = r"^I keep a second handle and let go of the first$")]
fn keep_second(world: &mut Spec) {
    add(world, "keep_second()".to_owned());
}

// ---------------------------------------------------------------- judging

#[then(regex = r"^I get a container$")]
fn got_container(world: &mut Spec) {
    let run = run(world);
    assert_eq!(run.one("started"), "true", "{:?}", run.facts);
}

#[then(regex = r#"^its host is "(.+)"$"#)]
fn its_host(world: &mut Spec, host: String) {
    assert_eq!(run(world).one("host"), host);
}

#[then(regex = r"^its port is the host port the daemon chose for (\d+)$")]
fn typed_port(world: &mut Spec, container_port: u16) {
    let run = run(world);
    let published = run
        .created
        .last()
        .expect("a container was created")
        .published[&format!("{container_port}/tcp")];
    assert_eq!(run.one("port"), published.to_string());
}

#[then(regex = r#"^its URL is "(.+)"$"#)]
fn its_url(world: &mut Spec, url: String) {
    let run = run(world);
    assert_eq!(run.one("url"), url.replace("{port}", run.one("port")));
}

#[then(regex = r"^port (\d+) is published on the host port the daemon chose$")]
fn published(world: &mut Spec, port: u16) {
    let run = run(world);
    let container = run.created.last().expect("a container was created");
    assert_eq!(
        run.one(&format!("port.{port}")),
        container.published[&format!("{port}/tcp")].to_string()
    );
}

#[then(regex = r"^ports (\d+) and (\d+) are on different host ports$")]
fn different_ports(world: &mut Spec, first: u16, second: u16) {
    let run = run(world);
    assert_ne!(
        run.one(&format!("port.{first}")),
        run.one(&format!("port.{second}"))
    );
}

#[then(
    regex = r#"^the daemon was asked for the image "(.+)" with the command "(.*)" and the variable "(.*)"$"#
)]
fn asked_for(world: &mut Spec, image: String, command: String, variable: String) {
    let run = run(world);
    let container = run.created.last().expect("a container was created");
    assert_eq!(container.image, image);
    assert_eq!(container.cmd.join(" "), command);
    if !variable.is_empty() {
        assert!(
            container.env.contains(&variable),
            "{variable} is not in {:?}",
            container.env
        );
    }
}

#[then(regex = r"^the daemon pulled the image once$")]
fn pulled_once(world: &mut Spec) {
    let pulls = run(world)
        .requests
        .iter()
        .filter(|r| *r == "POST /images/create")
        .count();
    assert_eq!(pulls, 1);
}

#[then(regex = r"^the daemon was asked nothing$")]
fn asked_nothing(world: &mut Spec) {
    let run = run(world);
    assert!(run.requests.is_empty(), "{:?}", run.requests);
}

#[then(regex = r"^the daemon holds (\d+) containers?$")]
fn holds(world: &mut Spec, count: usize) {
    let run = run(world);
    assert_eq!(run.held.len(), count, "{:?}", run.held);
}

#[then(regex = r"^the daemon holds no containers( once the script has ended)?$")]
fn holds_none(world: &mut Spec, _once_ended: String) {
    let run = run(world);
    assert!(run.held.is_empty(), "{:?}", run.held);
}

#[then(regex = r"^the container is stopped before it is removed$")]
fn stopped_before_removed(world: &mut Spec) {
    let requests = &run(world).requests;
    let stop = requests
        .iter()
        .position(|r| r == "POST /containers/:id/stop")
        .expect("a stop");
    let remove = requests
        .iter()
        .position(|r| r == "DELETE /containers/:id")
        .expect("a removal");
    assert!(
        stop < remove,
        "the container was removed before it was stopped: {requests:?}"
    );
}

#[then(regex = r"^stopping succeeds$")]
fn stopping_succeeds(world: &mut Spec) {
    let run = run(world);
    let results = run.all("stop.ok");
    assert!(
        !results.is_empty() && results.iter().all(|r| *r == "true"),
        "{:?}",
        run.facts
    );
}

#[then(regex = r"^stopping again succeeds$")]
fn stopping_again_succeeds(world: &mut Spec) {
    assert_eq!(run(world).one("again.ok"), "true");
}

#[then(regex = r#"^stopping fails with an error of kind "(.+)"$"#)]
fn stopping_fails(world: &mut Spec, kind: String) {
    let run = run(world);
    assert_eq!(run.one("stop.ok"), "nil", "{:?}", run.facts);
    assert_eq!(run.one("stop.error.kind"), kind);
}

#[then(regex = r#"^asking raises "(.+)"$"#)]
fn asking_raises(world: &mut Spec, text: String) {
    let run = run(world);
    assert!(run.one("asked.raised").contains(&text), "{:?}", run.facts);
}

#[then(regex = r#"^I get nil and an error of kind "(.+)" for "(.+)"$"#)]
fn error_of_kind(world: &mut Spec, kind: String, op: String) {
    let run = run(world);
    assert_eq!(run.one("started"), "false");
    assert_eq!(run.one("error.kind"), kind, "{:?}", run.facts);
    assert_eq!(run.one("error.op"), op);
}

#[then(regex = r#"^the error says "(.+)"$"#)]
fn error_says(world: &mut Spec, text: String) {
    let message = run(world).one("error.message");
    assert!(message.contains(&text), "{message}");
}

#[then(regex = r"^the error is about port (\d+)$")]
fn error_port(world: &mut Spec, port: u16) {
    assert_eq!(run(world).one("error.port"), port.to_string());
}

#[then(regex = r#"^the call is refused with "(.+)"$"#)]
fn refused(world: &mut Spec, text: String) {
    let run = run(world);
    assert!(run.one("refused").contains(&text), "{:?}", run.facts);
}

fn main() {
    // SAFETY: nothing else has started: no thread reads the environment yet, and every neoc the spec runs inherits it.
    // Plain-text diagnostics: miette's narrow fallback width would break `neoc-{module}` at the hyphen.
    unsafe { std::env::set_var("NO_GRAPHICS", "1") };
    // every neoc process of the run reaches this daemon and no other
    Daemon::install();
    neoc_module_spec::run(env!("CARGO_MANIFEST_DIR"));
}
