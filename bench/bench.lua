-- testcontainers_modules' operations for the kit's bench, under neoc: `generic` given a table it refuses, which is all
-- the module does before Docker is asked anything. Starting a container needs a Docker daemon and is not benched.
local harness = require("harness")
local workloads = require("workloads")
local testcontainers_modules = require("testcontainers_modules")

local operations = {}
for _, name in ipairs(workloads.names) do
    table.insert(operations, {
        name = "refuse_" .. name,
        fn = function(spec)
            local ok, err = pcall(testcontainers_modules.generic, spec)
            assert(not ok, "accepted")
            return #tostring(err) > 0
        end,
        input = workloads.refused[name],
    })
end
harness.run(operations)
