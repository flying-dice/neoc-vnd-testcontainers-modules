# testcontainers_modules for neoc

[![Live CI status](https://github.com/flying-dice/neoc-vnd-testcontainers-modules/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/flying-dice/neoc-vnd-testcontainers-modules/actions/workflows/ci.yml)

<a href="https://github.com/flying-dice/neoc-vnd-testcontainers-modules/actions/workflows/ci.yml">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/flying-dice/neoc-vnd-testcontainers-modules/metrics/dashboard.dark.svg">
    <img alt="Module health dashboard: feature and unit coverage, platform validation and benchmark history. See CI for details." src="https://raw.githubusercontent.com/flying-dice/neoc-vnd-testcontainers-modules/metrics/dashboard.light.svg" width="420">
  </picture>
</a>

This repository serves the dashboard from its dedicated `metrics` branch, rendered by the pinned NeoC metrics reporter
from the actual hosted CI snapshots. The shared native-module CI workflow updates it after each push or manual run on
`main`; a measurement that CI could not collect is shown as unavailable. The CI badge above is live.

Disposable backing services in Docker, as a native [NeoC](https://github.com/flying-dice/neoc) module: `mysql()`,
`postgres()` and `generic(spec)` start a container, give back where it is, and `stop()` removes it. Scripts and tests use
this instead of depending on a server someone installed. It is the `vnd:testcontainers_modules` module of earlier NeoC
releases (whose source is in this repository's history, in `_legacy/`, until the port's commit that removes it), over the
[`testcontainers-modules`](https://crates.io/crates/testcontainers-modules) crate: the same three functions, the same
typed table `generic` takes, the same containers and the same typed errors.

```luau
local testcontainers = require("@testcontainers_modules")   -- an alias for the library, see "Get the library"

-- the typed shortcuts
local mysql = assert(testcontainers.mysql())
print(mysql:url())                 -- mysql://root@127.0.0.1:<port>/test
assert(mysql:stop())

-- any image
local redis = assert(testcontainers.generic({
    image = "redis",
    tag = "7-alpine",
    ports = { 6379 },
    wait = { type = "stdout", message = "Ready to accept connections" },
}))
print(redis:host(), redis:port(6379))   -- 127.0.0.1, the host port that reaches the container's 6379
assert(redis:stop())
```

These examples **start containers on the Docker daemon the machine points at** (`DOCKER_HOST`, else
`/var/run/docker.sock`) and pull images from the registries Docker is set up for. An app does that on purpose; none of
this repository's tests, doc examples or CI do (see [Testing](#testing)).

## The API

| Function | What it does |
|---|---|
| `mysql()` | a MySQL container (`mysql:8.1`), returned once MySQL accepts connections: a `MysqlContainer` |
| `postgres()` | a Postgres container (`postgres:11-alpine`), returned once Postgres accepts connections: a `PostgresContainer` |
| `generic(spec)` | a container of any image, returned once `spec.wait` has happened: a `GenericContainer` |

`generic` takes a typed table: `image` (required), `tag` (default `latest`), `ports` (TCP ports to publish), `env`, `cmd`
(the program, then its arguments) and `wait`, one of `{ type = "stdout", message = ... }`, `{ type = "stderr", message =
... }`, `{ type = "seconds", seconds = ... }` and `{ type = "healthcheck" }` (nothing when not given). A missing `image`, a
key the table does not have or a `wait` of another kind is refused as a wrong argument, with its place, before Docker is
asked anything.

| Container | Members |
|---|---|
| `MysqlContainer` | `url()` (user `root`, no password, database `test`), `host()`, `port()` (the host port of 3306), `stop()` |
| `PostgresContainer` | `url()` (user, password and database `postgres`), `host()`, `port()` (the host port of 5432), `stop()` |
| `GenericContainer` | `host()`, `port(container_port)` (only for a port in `ports`), `stop()` |

`host()` is always `"127.0.0.1"`, as in the linked module: a Docker daemon on another machine is not supported.

- A failure is a typed error returned as `nil, err`: `err.kind` is `docker` (Docker refused or could not be reached: no
  daemon, no such image, a name in use), `not_ready` (the container started and what was waited for did not happen: the
  message never came, it exited, the wait timed out), `not_exposed` (`err.port` is not a port it was started with) or
  `other`. `err.reason` and `err.message` say it in words; `err.op` names the call.
- `stop()` returns `true`, or `nil` and the error. Stopping a stopped container succeeds.
- `port(p)` of a port that was not exposed **raises** the typed `not_exposed` error.
- A container whose start failed after it was created (a wait that did not happen, a port that was not published) is
  removed before the failure is returned.

### What differs from the linked `vnd:testcontainers_modules`

- **Calls block.** A native module cannot yield, so `mysql`, `postgres`, `generic` and `stop` block the script until the
  container is ready, has failed, or has been stopped (an image pull included). Other coroutines of the same script do
  not run meanwhile. The Docker calls run on a runtime of this module's own (two threads, `neoc-testcontainers`, started
  on the first call), which a native module needs because it has no mlua `async` and links its own tokio.
- **Cleanup runs on that runtime.** `testcontainers` removes a container when its handle is dropped, and that needs a
  Tokio runtime. A script's handle is dropped by Lua's collector, or when the Lua state closes, on a thread that has none,
  so the last owner of a container removes it itself, on the module's runtime, and waits for it. A container that is not
  stopped is therefore removed when its handle is collected or the state closes, as the linked module's was. A process
  that ends without closing its Lua state, or is killed, leaves its containers behind: call `stop()` where that matters.
- **Naming and grant.** `require("@testcontainers_modules")` through an alias, granted by the library's name
  (`--allow testcontainers_modules`), where the linked module was `require("vnd:testcontainers_modules")` and a built-in.
- **No driver glue.** The linked module's tests opened the containers with `vnd:sqlx_mysql` and `vnd:sqlx_postgres`.
  Those are separate modules now; the URL each container gives is the one their `open` takes.

### What the grant means

A native library has the process's full power: a script that holds `testcontainers_modules` can start any image on the
Docker daemon the process can reach, which is root on the daemon's host, as for Docker's own socket. Give the grant only
to the apps that need it, and trust where the library came from (the `.sha256` checks the archive against its download,
not its publisher).

## Get the library

Each release has one archive per machine, with a `.sha256` next to it. Download it once per machine, into a `native/`
folder in your project:

| machine | `t` | `e` |
|---|---|---|
| Linux x86-64 | `x86_64-unknown-linux-gnu` | `so` |
| Linux arm64 | `aarch64-unknown-linux-gnu` | `so` |
| macOS arm64 | `aarch64-apple-darwin` | `dylib` |
| macOS x86-64 | `x86_64-apple-darwin` | `dylib` |

```sh
v=<version> t=x86_64-unknown-linux-gnu e=so   # your machine's row; <version> is a release of this repository
a=neoc-testcontainers_modules-$v-$t.tar.gz
u=https://github.com/flying-dice/neoc-vnd-testcontainers-modules/releases/download/v$v
curl -fsSLO "$u/$a" && curl -fsSLO "$u/$a.sha256" && shasum -a 256 -c "$a.sha256" &&
  mkdir -p native && tar xzf "$a" -C native "neoc-testcontainers_modules.$e" "types/testcontainers_modules.d.luau" &&
  mv "native/neoc-testcontainers_modules.$e" "native/testcontainers_modules.$e" && rm "$a" "$a.sha256"
```

Nothing is unpacked unless both downloads succeed and `shasum` prints `OK`. Alias the library in your project's
`.luaurc` (`{ "aliases": { "testcontainers_modules": "./native/testcontainers_modules" } }`), require it as
`require("@testcontainers_modules")`, and grant it by its library name, in the project's `neoc.json`
(`{ "allow": ["testcontainers_modules"] }`) or on the command line: `neoc run --allow testcontainers_modules main.luau`.
Don't commit `native/`. Native modules aren't supported on Windows.
[NeoC's native-modules guide for v0.3.1](https://github.com/flying-dice/neoc/blob/v0.3.1/_docs/native-modules/neoc.md)
has the rest.

The archive's declarations, now at `native/types/testcontainers_modules.d.luau`, declare `require("testcontainers_modules")`
only, so luau-lsp rejects `require("@testcontainers_modules")` with them as they are. Leave that file as it is and give
luau-lsp a copy that also accepts the alias, in place of it:

```sh
awk '{ print } $0 == "declare require: ((path: \"testcontainers_modules\") -> testcontainers_modules)" { printf "\t& ((path: \"@testcontainers_modules\") -> testcontainers_modules)\n" }' \
  native/types/testcontainers_modules.d.luau > testcontainers_modules.alias.d.luau
```

## Migrating from the built-in module

1. Get the library as above and add the alias.
2. Replace `require("vnd:testcontainers_modules")` with `require("@testcontainers_modules")`, and grant the library
   (`--allow testcontainers_modules`) to the apps that use it.
3. Expect the calls to block the script (see [What differs](#what-differs-from-the-linked-vndtestcontainers_modules)).
   Nothing else about the API changed.

## Testing

No test, doc example or CI step of this repository starts, stops or removes a container on a real Docker daemon, and none
reads the machine's Docker credentials or configuration:

- **A mock daemon.** [`tests/support/docker.rs`](tests/support/docker.rs) is a Docker Engine API daemon on a loopback
  port, in the test process. It answers the calls `testcontainers` makes (create, pull, start, inspect, logs, stop,
  remove), keeps what it was asked, and behaves by the image's name (a MySQL that logs what MySQL's ready conditions wait
  for, a container that exits at once, a health check that fails, a port that is not published, a daemon that refuses or
  drops the connection). `DOCKER_HOST` names it for the test process and for every neoc process the spec starts, and the
  fixture refuses to go on if `DOCKER_HOST` names anything else. The kit's container has no Docker socket.
- **Unit tests** (`src/lib_tests.rs`, `src/container_tests.rs`, Luau embedded): the typed error and its mapping from
  `testcontainers`' errors, every kind of wait, every failure path and the cleanup after it, the pull, the container's
  removal on `stop`, on collection, on the state closing and on the last of several owners going, and the module's
  runtime, including a handle dropped on one of its own threads. The declarations and the examples in the doc comments
  are checked by `neoc_module::module!`; those examples start nothing (they show a refusal, and define what an app does
  without calling it).
- **The spec** (`features/`, `tests/spec.rs`): the user stories, run in neoc against the built library, on the mock.
- **A real daemon** is for the app that owns it: run the examples above by hand, on a machine whose Docker you mean to use.

## Develop

Every check runs in the neoc module kit, the image of the NeoC version this module builds against, from the repository
root. It builds what it tests and writes reports to `bench/out/`:

```sh
kit() { docker run --rm -v "$PWD:/work" -v neoc-kit-cache:/cache ghcr.io/flying-dice/neoc-module-kit:0.3.1 "$@"; }
kit doctor --strict             # the pins and the DRY rules, as CI checks them; builds nothing
kit spec                        # the module's timings, then every feature against the built library
kit spec --coverage --no-bench  # feature coverage of src/ lines, through the features alone
kit coverage-units              # unit coverage of src/ lines, through the unit tests alone
kit lint                        # rustfmt's default style and clippy -D warnings
kit units                       # instructions per call
```

`NEOC_REGENERATE=1 cargo test --no-default-features --lib` rewrites the declarations after an API change. Clone with
`--recurse-submodules` (or `git submodule update --init`) for the two agent skills in `.agents/skills/`, linked for
Claude Code from `.claude/skills/`. The coverage figures are CI's to report; this README states none.

## Performance

What the bench times is what the module does without a Docker daemon: `generic` given a table it refuses
([`bench/workloads.lua`](bench/workloads.lua), [`bench/bench.lua`](bench/bench.lua)), and the unit benches count the
instructions of the same calls ([`benches/units.rs`](benches/units.rs)). Starting, waiting for and stopping a container
is dominated by Docker, and is not benched.

**Gap: there is no comparison.** The kit's other modules are benched against the library people use today. For
containers there is none on Lute or OpenResty to measure against, and a hand-written Docker client in Luau would measure
that script, not an alternative. The one reference in [`bench/kit.toml`](bench/kit.toml) (`lute-none`) therefore offers no
operation: the kit reports each as "not provided" and gates nothing. Until an honest reference exists the module's timings
stand alone, with no ratio.

## Releasing

CI (`.github/workflows/ci.yml`) runs NeoC's shared native-module workflow at NeoC v0.3.1; `release.yml` is its release
workflow. Releases of this repository that already exist, with their assets, stay as they are. To release this port:

1. Check the existing tags (`gh release list`, `git ls-remote --tags origin`) and set `version` in `Cargo.toml` to one not
   yet released: `0.1.0` is a placeholder, and a version already released is never rebuilt over.
2. Tag `v<version>` on `main`. `release.yml` builds Linux x86-64 and arm64 and macOS arm64 and x86-64, checks each with that
   NeoC release, and attaches `neoc-testcontainers_modules-<version>-<target>.tar.gz` and its `.sha256` to the release.
   Running it by hand against `main` is a packaging rehearsal that publishes nothing.
3. The `_legacy/` folder is removed from the tree by the port; the old source stays in git history (`git show
   0623c1f^:src/lib.rs`).

## NeoC version

This module builds against NeoC v0.3.1, pinned where the kit refuses to see them differ: `neoc-module` and
`neoc-module-spec` in `Cargo.toml` (`tag = "v0.3.1"`, locked in `Cargo.lock`), `ci.yml` and `release.yml`
(`@v0.3.1` with `neoc: 0.3.1`) and the kit image (`:0.3.1`, above). To move to a newer NeoC, change all of them together,
run `cargo update -p neoc-module -p neoc-module-spec`, regenerate the declarations and run every check.

## Licence

MIT or Apache-2.0, at your option, as NeoC: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
