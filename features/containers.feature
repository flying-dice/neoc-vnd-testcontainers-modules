Feature: Start a disposable container of any image
  As a developer of an app that needs a backing service
  I want to start a container of any image, with the command, environment and ports I name
  So that my scripts and tests do not depend on a server someone installed

  Scenario: A container is started with its image, tag, command and environment
    Given a container started from { image = "alpine", tag = "3.19", cmd = { "sleep", "60" }, env = { FOO = "bar" } }
    Then I get a container
    And its host is "127.0.0.1"
    And the daemon was asked for the image "alpine:3.19" with the command "sleep 60" and the variable "FOO=bar"

  Scenario: The tag is latest when none is given
    Given a container started from { image = "alpine" }
    Then I get a container
    And the daemon was asked for the image "alpine:latest" with the command "" and the variable ""

  Scenario Outline: A container is returned once what it was told to wait for has happened
    Given a container started from { image = "<image>", tag = "<tag>", ports = { <port> }, wait = <wait> }
    Then I get a container
    And port <port> is published on the host port the daemon chose

    Examples:
      | image       | tag       | port | wait                                                                         |
      | redis       | 7-alpine  | 6379 | { type = "stdout", message = "Ready to accept connections" }                 |
      | nginx       | 1.27-alpine | 80 | { type = "stderr", message = "start worker processes" }                      |
      | healthy-app | 1         | 8080 | { type = "healthcheck" }                                                     |
      | alpine      | 3.19      | 8081 | { type = "seconds", seconds = 0 }                                            |

  Scenario: Several ports are published, each on a host port of its own
    Given a container started from { image = "nginx", tag = "1.27-alpine", ports = { 80, 443 }, wait = { type = "stderr", message = "start worker processes" } }
    Then I get a container
    And port 80 is published on the host port the daemon chose
    And port 443 is published on the host port the daemon chose
    And ports 80 and 443 are on different host ports

  Scenario: An image the daemon does not have is pulled, then started
    Given a container started from { image = "busybox-for-the-pull", tag = "1.36" }
    Then I get a container
    And the daemon pulled the image once

  Scenario: A port the container was not started with has no host port
    Given a container started from { image = "alpine", tag = "3.19", ports = { 80 } }
    And I ask it for port 1234
    Then asking raises "not_exposed: port 1234 was not exposed at start"
