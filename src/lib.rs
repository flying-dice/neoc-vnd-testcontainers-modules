//! `require("@testcontainers_modules")`: disposable backing services in Docker, as a native neoc module. It is the
//! `vnd:testcontainers_modules` module of earlier neoc releases (the `testcontainers-modules` crate), with the same
//! functions, the same typed table `generic` takes, the same containers and the same typed errors.
//!
//! Start MySQL or Postgres in a Docker container, get a connection URL, stop it when done. Scripts (and tests) use
//! this instead of depending on a server someone installed. `generic` runs any image: its name, tag, exposed ports,
//! environment, command and what to wait for. The examples below start containers on the Docker daemon the machine
//! points at (`DOCKER_HOST`, else `/var/run/docker.sock`), so an app does that on purpose:
//!
//! ```lua
//! local testcontainers_modules = require("@testcontainers_modules")
//!
//! -- the typed shortcuts
//! local mysql = assert(testcontainers_modules.mysql())
//! local url = mysql:url() -- "mysql://root@127.0.0.1:<port>/test"
//! mysql:stop()
//!
//! -- any image
//! local redis = assert(testcontainers_modules.generic({
//!     image = "redis",
//!     tag = "7-alpine",
//!     ports = { 6379 },
//!     wait = { type = "stdout", message = "Ready to accept connections" },
//! }))
//! local host = redis:host() -- "127.0.0.1"
//! local port = redis:port(6379) -- the port of the host that reaches the container's 6379
//! redis:stop()
//! ```
//!
//! **What differs from the linked module.** A native module cannot yield, so `mysql`, `postgres`, `generic` and `stop`
//! **block the script until the container is ready, has failed, or has been stopped** (image pulls included). Other
//! coroutines of the same script do not run meanwhile. Docker calls run on a runtime of this module's own (see
//! `container.rs`), so a container that is not stopped is stopped and removed **when its handle is collected or the
//! Lua state closes**, on that runtime, as the linked module's handle did. Call `stop` to know it happened: a process
//! that ends without closing its Lua state leaves its containers behind.
//!
//! A native module has the process's full power, so it is granted by its library name (`--allow testcontainers_modules`,
//! or `{ "allow": ["testcontainers_modules"] }` in `neoc.json`), and a script that holds the grant can start any image on
//! the Docker daemon the process can reach: that is root on the daemon's host, as for Docker's own socket. Grant it to
//! the apps that need it, and no others.
//!
//! The API's rules:
//! - A failure is a typed [`ContainerError`](api::ContainerError) (`docker`, `not_ready`, `not_exposed`, `other`),
//!   returned as `nil, err`.
//! - What `generic` takes is a typed table: a missing `image`, a key it does not have, a `wait` whose `type` is not one
//!   of its kinds are refused as a wrong argument, with the place.
//! - `stop` returns `true`, or `nil` and the error.
//! - `GenericContainer:port` of a port that was not exposed raises a typed `not_exposed` error with the `port`.

// What mlua-ir's macros imply for the module below: a script's value is read before the call, so a function takes it
// owned (`needless_pass_by_value`).
#![allow(clippy::needless_pass_by_value)]

use neoc_module::mlua_ir;

mod container;

/// Disposable MySQL, Postgres and any other image, in Docker.
#[mlua_ir::module("testcontainers_modules")]
mod api {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::container::{Running, launch};
    use super::mlua_ir;
    use containers::mysql::Mysql;
    use containers::postgres::Postgres;
    use containers::testcontainers::core::{IntoContainerPort, WaitFor};
    use containers::testcontainers::{
        ContainerRequest, GenericImage, ImageExt, TestcontainersError,
    };
    use mlua_ir::{LuaError, Object, Raise, Shape};
    use serde::{Deserialize, Serialize};

    /// Where a container's ports are published.
    const HOST: &str = "127.0.0.1";

    /// Why a container did not start, stop or answer.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error, LuaError)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    pub enum ContainerError {
        /// Docker refused or could not be reached: no daemon, no such image, a name in use.
        #[error("{reason}")]
        Docker {
            /// What the Docker client said.
            reason: String,
        },
        /// The container started and what was waited for did not happen: the message never came, the container
        /// exited, the wait timed out.
        #[error("{reason}")]
        NotReady {
            /// What was waited for, and how it ended.
            reason: String,
        },
        /// The port is not one the container was started with (`ports`).
        #[error("port {port} was not exposed at start")]
        NotExposed {
            /// The container's port that was asked for.
            port: u16,
        },
        /// Anything else, reported and never hidden.
        #[error("{reason}")]
        Other {
            /// What went wrong.
            reason: String,
        },
    }

    impl From<TestcontainersError> for ContainerError {
        fn from(error: TestcontainersError) -> Self {
            let reason = error.to_string();
            match error {
                TestcontainersError::Client(_) => Self::Docker { reason },
                TestcontainersError::WaitContainer(_) => Self::NotReady { reason },
                TestcontainersError::PortNotExposed { port, .. } => Self::NotExposed {
                    port: match port {
                        containers::testcontainers::core::ContainerPort::Tcp(port)
                        | containers::testcontainers::core::ContainerPort::Udp(port)
                        | containers::testcontainers::core::ContainerPort::Sctp(port) => port,
                    },
                },
                _ => Self::Other { reason },
            }
        }
    }

    /// A MySQL server in a container.
    #[derive(Clone, Object)]
    pub struct MysqlContainer {
        running: Running<Mysql>,
        port: u16,
    }

    #[mlua_ir::object]
    impl MysqlContainer {
        /// The connection URL, as a MySQL driver takes it: user `root`, no password, database `test`.
        pub fn url(&self) -> String {
            format!("mysql://root@{HOST}:{}/test", self.port)
        }

        /// The host the container's ports are published on: `"127.0.0.1"`.
        pub fn host(&self) -> String {
            HOST.to_owned()
        }

        /// The host's port that reaches MySQL's 3306.
        pub fn port(&self) -> u16 {
            self.port
        }

        /// Stop the container and remove it. Stopping a stopped one succeeds. A container that is not stopped is
        /// stopped when its handle is collected. Blocks until it is done.
        pub fn stop(&self) -> Result<(), ContainerError> {
            Ok(self.running.stop()?)
        }
    }

    /// A Postgres server in a container.
    #[derive(Clone, Object)]
    pub struct PostgresContainer {
        running: Running<Postgres>,
        port: u16,
    }

    #[mlua_ir::object]
    impl PostgresContainer {
        /// The connection URL, as a Postgres driver takes it: user `postgres`, password `postgres`, database
        /// `postgres`.
        pub fn url(&self) -> String {
            format!("postgres://postgres:postgres@{HOST}:{}/postgres", self.port)
        }

        /// The host the container's ports are published on: `"127.0.0.1"`.
        pub fn host(&self) -> String {
            HOST.to_owned()
        }

        /// The host's port that reaches Postgres's 5432.
        pub fn port(&self) -> u16 {
            self.port
        }

        /// Stop the container and remove it. Stopping a stopped one succeeds. A container that is not stopped is
        /// stopped when its handle is collected. Blocks until it is done.
        pub fn stop(&self) -> Result<(), ContainerError> {
            Ok(self.running.stop()?)
        }
    }

    /// Start a MySQL container as the image is by default (`mysql:8.1`); it is returned once MySQL accepts
    /// connections. Blocks until then. It starts a container on the machine's Docker daemon: the example below
    /// defines how a script does it without doing it.
    ///
    /// ```luau
    /// local function disposable_mysql()
    ///     local mysql = assert(testcontainers_modules.mysql())
    ///     local url = mysql:url() -- "mysql://root@127.0.0.1:<port>/test"
    ///     assert(mysql:stop())
    ///     return url
    /// end
    /// assert(type(disposable_mysql) == "function") -- an app calls it; this example only checks its shape
    /// ```
    pub fn mysql() -> Result<MysqlContainer, ContainerError> {
        let (running, mapped) = launch(Mysql::default(), &[3306])?;
        Ok(MysqlContainer {
            running,
            port: mapped[&3306],
        })
    }

    /// Start a Postgres container as the image is by default (`postgres:11-alpine`); it is returned once Postgres
    /// accepts connections. Blocks until then. It starts a container on the machine's Docker daemon: the example
    /// below defines how a script does it without doing it.
    ///
    /// ```luau
    /// local function disposable_postgres()
    ///     local postgres = assert(testcontainers_modules.postgres())
    ///     local url = postgres:url() -- "postgres://postgres:postgres@127.0.0.1:<port>/postgres"
    ///     assert(postgres:stop())
    ///     return url
    /// end
    /// assert(type(disposable_postgres) == "function") -- an app calls it; this example only checks its shape
    /// ```
    pub fn postgres() -> Result<PostgresContainer, ContainerError> {
        let (running, mapped) = launch(Postgres::default(), &[5432])?;
        Ok(PostgresContainer {
            running,
            port: mapped[&5432],
        })
    }

    /// What a container must do before `generic` returns it.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Wait {
        /// It wrote `message` to its standard output.
        Stdout {
            /// The text to wait for, anywhere in the output.
            message: String,
        },
        /// It wrote `message` to its standard error.
        Stderr {
            /// The text to wait for, anywhere in the output.
            message: String,
        },
        /// `seconds` seconds passed.
        Seconds {
            /// How long to wait.
            seconds: u32,
        },
        /// Its image's health check reports it healthy.
        Healthcheck,
    }

    impl From<Wait> for WaitFor {
        fn from(wait: Wait) -> Self {
            match wait {
                Wait::Stdout { message } => WaitFor::message_on_stdout(message),
                Wait::Stderr { message } => WaitFor::message_on_stderr(message),
                Wait::Seconds { seconds } => WaitFor::seconds(seconds.into()),
                Wait::Healthcheck => WaitFor::healthcheck(),
            }
        }
    }

    /// The container `generic` starts.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    #[serde(deny_unknown_fields)]
    pub struct ContainerSpec {
        /// The image's name: `redis`, `registry:5000/team/app`.
        pub image: String,
        /// The image's tag; `latest` when not given.
        pub tag: Option<String>,
        /// The container's TCP ports to publish on the host; `port` gives where each one is.
        pub ports: Option<Vec<u16>>,
        /// Environment variables for the container.
        pub env: Option<HashMap<String, String>>,
        /// The command to run instead of the image's own: the program, then its arguments.
        pub cmd: Option<Vec<String>>,
        /// What to wait for before the container is returned; nothing when not given.
        pub wait: Option<Wait>,
    }

    fn request(spec: ContainerSpec) -> ContainerRequest<GenericImage> {
        let mut image =
            GenericImage::new(spec.image, spec.tag.unwrap_or_else(|| "latest".to_owned()));
        for port in spec.ports.iter().flatten() {
            image = image.with_exposed_port(port.tcp());
        }
        if let Some(wait) = spec.wait {
            image = image.with_wait_for(wait.into());
        }
        let mut request: ContainerRequest<GenericImage> = image.into();
        for (name, value) in spec.env.into_iter().flatten() {
            request = request.with_env_var(name, value);
        }
        if let Some(cmd) = spec.cmd {
            request = request.with_cmd(cmd);
        }
        request
    }

    /// A container of any image.
    #[derive(Clone, Object)]
    pub struct GenericContainer {
        running: Running<GenericImage>,
        /// The container's port to the host's, for every port it was started with: `port` only looks one up.
        ports: Arc<HashMap<u16, u16>>,
    }

    #[mlua_ir::object]
    impl GenericContainer {
        /// The host the container's ports are published on: `"127.0.0.1"`.
        pub fn host(&self) -> String {
            HOST.to_owned()
        }

        /// The host's port that reaches the container's `container_port`. Only the ports the container was started
        /// with (`ports`) have one; a port that was not raises `not_exposed`.
        pub fn port(&self, container_port: u16) -> Result<u16, Raise<ContainerError>> {
            let port = self.ports.get(&container_port).copied();
            Ok(port.ok_or(ContainerError::NotExposed {
                port: container_port,
            })?)
        }

        /// Stop the container and remove it. Stopping a stopped one succeeds. A container that is not stopped is
        /// stopped when its handle is collected. Blocks until it is done.
        pub fn stop(&self) -> Result<(), ContainerError> {
            Ok(self.running.stop()?)
        }
    }

    /// Start a container of any image; it is returned once what `wait` names has happened (at once without it).
    /// Blocks until then, an image pull included. A table this function cannot take is refused before Docker is
    /// asked anything. A valid one starts a container on the machine's Docker daemon: the example below shows a
    /// refusal, which needs none, and defines how a script starts one without starting it.
    ///
    /// ```luau
    /// local refused, err = pcall(testcontainers_modules.generic, { image = "alpine", tga = "3.19" })
    /// assert(not refused and tostring(err):find("unknown field `tga`", 1, true))
    ///
    /// local function disposable_nginx()
    ///     local nginx = assert(testcontainers_modules.generic({
    ///         image = "nginx",
    ///         tag = "1.27-alpine",
    ///         ports = { 80 },
    ///         wait = { type = "stderr", message = "start worker processes" },
    ///     }))
    ///     local address = nginx:host() .. ":" .. nginx:port(80)
    ///     assert(nginx:stop())
    ///     return address
    /// end
    /// assert(type(disposable_nginx) == "function") -- an app calls it; this example only checks its shape
    /// ```
    pub fn generic(image: ContainerSpec) -> Result<GenericContainer, ContainerError> {
        let exposed = image.ports.clone().unwrap_or_default();
        let (running, ports) = launch(request(image), &exposed)?;
        Ok(GenericContainer {
            running,
            ports: Arc::new(ports),
        })
    }
}

neoc_module::module!(testcontainers_modules, api);

#[cfg(all(test, not(feature = "module")))]
#[path = "lib_tests.rs"]
mod tests;
