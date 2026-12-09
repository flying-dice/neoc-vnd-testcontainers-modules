-- testcontainers_modules' Lute reference: none. Lute's library has no way to start, wait for and stop a container
-- through a Docker daemon, and a script that spoke the Docker Engine API by hand would be measuring that script and not
-- an alternative people use. So this reference offers no operation: the kit reports each as "not provided", gates
-- nothing, and the module's timings stand alone. It still finishes, as the kit requires of every side.
local harness = require("./harness")
local process = require("@lute/process")

harness.run({}, process.args)
