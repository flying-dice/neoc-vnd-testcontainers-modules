Feature: Start MySQL or Postgres without writing anything about them
  As a developer who tests against a database
  I want one call that gives me a database that is ready, and the URL to reach it
  So that I need no server installed, and no image or port to name

  Scenario: A MySQL container is ready, and its URL names user root and database test
    Given a MySQL container
    Then I get a container
    And its host is "127.0.0.1"
    And its port is the host port the daemon chose for 3306
    And its URL is "mysql://root@127.0.0.1:{port}/test"
    And the daemon was asked for the image "mysql:8.1" with the command "" and the variable "MYSQL_DATABASE=test"

  Scenario: A Postgres container is ready, and its URL names user, password and database postgres
    Given a Postgres container
    Then I get a container
    And its host is "127.0.0.1"
    And its port is the host port the daemon chose for 5432
    And its URL is "postgres://postgres:postgres@127.0.0.1:{port}/postgres"
    And the daemon was asked for the image "postgres:11-alpine" with the command "-c fsync=off" and the variable "POSTGRES_USER=postgres"
