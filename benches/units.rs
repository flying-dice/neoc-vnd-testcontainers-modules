//! Unit benches: instructions per call of the module's own work, counted by callgrind (gungraun), with Luau embedded.
//! Deterministic, so a change of 1% shows. The neoc module kit runs them (`kit units`, and
//! `-- --save-baseline=NAME` / `-- --baseline=NAME` to compare).
//!
//! The calls are the ones bench/workloads.lua names, and none of them reaches Docker: a table the module refuses is
//! read, checked against `generic`'s typed table and turned into the error a script gets. Each bench builds its Lua
//! state in a setup that is not counted, and returns the state, so that dropping it is not counted either.

use std::hint::black_box;

use gungraun::prelude::*;
use neoc_module::mlua::prelude::*;

/// A Lua state as neoc sets one up, the module's `generic`, and one of bench/workloads.lua's refused tables.
fn refusing(name: &str) -> (Lua, LuaFunction, LuaValue) {
    let lua = neoc_module::testing::lua();
    let exports = testcontainers_modules::testcontainers_modules(&lua).unwrap();
    let workloads: LuaTable = lua
        .load(include_str!("../bench/workloads.lua"))
        .eval()
        .expect("workloads.lua runs");
    let spec: LuaValue = workloads
        .get::<LuaTable>("refused")
        .unwrap()
        .get(name)
        .unwrap();
    (lua, exports.get("generic").unwrap(), spec)
}

fn refuse((lua, generic, spec): (Lua, LuaFunction, LuaValue)) -> (Lua, bool) {
    let refused = black_box(&generic)
        .call::<LuaValue>(black_box(spec))
        .is_err();
    (lua, refused)
}

// `generic` given a table it refuses, before Docker is asked anything.
#[library_benchmark]
#[bench::unknown_key(args = ("unknown_key"), setup = refusing)]
#[bench::port_out_of_range(args = ("port_out_of_range"), setup = refusing)]
#[bench::unknown_wait(args = ("unknown_wait"), setup = refusing)]
#[bench::wrong_type(args = ("wrong_type"), setup = refusing)]
fn refused(input: (Lua, LuaFunction, LuaValue)) -> (Lua, bool) {
    refuse(input)
}

library_benchmark_group!(name = units, benchmarks = [refused]);
main!(library_benchmark_groups = units);
