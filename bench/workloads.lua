-- The tables testcontainers_modules is measured with, defined once. Plain Lua that runs unchanged under neoc (Luau):
-- bench.lua times the module refusing them (no Docker daemon is involved, so nothing here starts a container), and
-- benches/units.rs counts the instructions of the same calls.
local workloads = {}

-- Tables `generic` refuses before Docker is asked anything: each fails in a different part of the typed table.
workloads.refused = {
    unknown_key = { image = "alpine", tga = "3.19" },
    port_out_of_range = { image = "alpine", ports = { 70000 } },
    unknown_wait = { image = "alpine", wait = { type = "nonsense" } },
    wrong_type = { image = 42 },
}

-- The order the benches visit them in.
workloads.names = { "unknown_key", "port_out_of_range", "unknown_wait", "wrong_type" }

return workloads
