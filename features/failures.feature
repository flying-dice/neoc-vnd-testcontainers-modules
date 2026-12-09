Feature: Know why a container did not start, without the script crashing
  As a developer
  I want a typed reason when Docker refuses, when a container is not ready, or when a port is not there
  So that I can tell a missing daemon from a slow service from a mistake in my own call

  Scenario Outline: Docker refusing is a docker error
    Given a container started from { image = "<image>", tag = "0.0.0" }
    Then I get nil and an error of kind "docker" for "testcontainers_modules.generic"
    And the error says "<reason>"
    And the daemon holds no containers

    Examples:
      | image              | reason                                      |
      | neoc-no-such-image | pull access denied                          |
      | refuses-create     | the daemon refuses to create this container |
      | drops-connection   | failed to create a container                |

  Scenario Outline: A container that is not ready is removed, and says what it was waiting for
    Given a container started from { image = "<image>", wait = <wait> }
    Then I get nil and an error of kind "not_ready" for "testcontainers_modules.generic"
    And the daemon holds no containers

    Examples:
      | image         | wait                                           |
      | exits-at-once | { type = "stdout", message = "never" }         |
      | alpine        | { type = "stdout", message = "never written" } |
      | sick-app      | { type = "healthcheck" }                       |
      | no-health-app | { type = "healthcheck" }                       |

  Scenario: A port the daemon did not publish is not exposed, and the container is removed
    Given a container started from { image = "unpublished", ports = { 8080 } }
    Then I get nil and an error of kind "not_exposed" for "testcontainers_modules.generic"
    And the error is about port 8080
    And the daemon holds no containers

  Scenario: A container the daemon will not stop is still removed, and the refusal is reported
    Given a container started from { image = "stubborn" }
    And I stop it
    Then stopping fails with an error of kind "docker"
    And the daemon holds no containers
