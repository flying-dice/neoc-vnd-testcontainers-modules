Feature: A call that is wrong is refused before Docker is asked anything
  As a developer
  I want a mistake in the table I pass to be refused with its place
  So that I fix my script and no container is started by a typo

  Scenario Outline: A table generic cannot take is refused
    When I start a container from <spec>
    Then the call is refused with "testcontainers_modules.generic: argument #1 'image'"
    And the call is refused with "<detail>"
    And the daemon was asked nothing

    Examples:
      | spec                                                      | detail                  |
      | {}                                                        | image                   |
      | { image = 42 }                                            | image                   |
      | { image = "alpine", tga = "3.19" }                        | unknown field `tga`     |
      | { image = "alpine", ports = { 70000 } }                   | ports[1]                |
      | { image = "alpine", ports = { http = 80 } }               | ports                   |
      | { image = "alpine", wait = { type = "nonsense" } }        | `type` must be one of   |
      | { image = "alpine", wait = { type = "seconds" } }         | seconds                 |
      | { image = "alpine", wait = { type = "log", message = "ready" } } | `type` must be one of |
      | "alpine"                                                  | image                   |
