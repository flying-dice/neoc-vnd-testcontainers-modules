Feature: Containers go away when the script is done with them
  As a developer who runs tests again and again
  I want a container removed when I stop it, and when I forget to
  So that nothing piles up on the machine

  Scenario: Stopping removes the container
    Given a container started from { image = "alpine", tag = "3.19" }
    And I stop it
    Then stopping succeeds
    And the daemon holds no containers

  Scenario: Stopping a stopped container succeeds
    Given a container started from { image = "alpine", tag = "3.19" }
    And I stop it
    And I stop it again
    Then stopping again succeeds
    And the daemon holds no containers

  Scenario: Stopping a MySQL and a Postgres container removes both
    Given a MySQL container
    And I stop it
    And a Postgres container
    And I stop it
    Then stopping succeeds
    And the daemon holds no containers

  Scenario: A container the script lets go of is removed by the time the script has ended
    Given a container started from { image = "alpine", tag = "3.19" }
    And I let go of it
    Then the daemon holds no containers once the script has ended

  Scenario: A container that is never stopped is removed when the script ends
    Given a container started from { image = "alpine", tag = "3.19" }
    Then I get a container
    And the daemon holds no containers once the script has ended

  Scenario: A container shared by two handles is removed once the script has ended
    Given a container started from { image = "alpine", tag = "3.19" }
    And I keep a second handle and let go of the first
    Then the daemon holds no containers once the script has ended
