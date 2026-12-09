The CircleCI orb (with CLI 0.2.62) retries the CLI's download when it fails part-way, so a passing network error no longer fails the `install` step.
