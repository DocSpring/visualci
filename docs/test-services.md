# Test services on docspring-dev

The app's tests, the screenshots, the journeys and a seeded dev server need a Postgres and an S3-compatible blob
store. CI starts its own for each job (`scripts/ci/s3.sh` and the workflow's `services:`). A build box other than
docspring-dev does the same for app/'s tests (`scripts/on-dev`'s `services`, throwaway containers on free ports).
docspring-dev keeps two long-lived ones that every checkout there shares:

| Container           | Image                                                 | Address           | Data                                                   |
| ------------------- | ----------------------------------------------------- | ----------------- | ------------------------------------------------------ |
| `visualci-postgres` | `postgres:17`                                         | `127.0.0.1:55433` | a Docker volume: the development and per-story test databases |
| `visualci-minio`    | `docspringcom/ci:minio-RELEASE.2025-09-07T16-13-09Z`  | `127.0.0.1:59000` | none: the tests make their bucket (`testing::blob_store`) |

Both run with `--restart unless-stopped`. Their credentials are in the containers' environment
(`POSTGRES_USER`/`POSTGRES_PASSWORD`/`POSTGRES_DB`, `MINIO_ROOT_USER`/`MINIO_ROOT_PASSWORD`). MinIO's are the ones
`app/src/testing.rs` uses. Postgres's superuser isn't `visualci`, but every time Postgres answers the script below
creates a `visualci` login (password `visualci`, allowed to create databases, not a superuser) when it's missing, so
`testing.rs`'s default `postgres://visualci:visualci@127.0.0.1:55433/visualci_app_test` works there too. A test run can
still name its own database in `VISUALCI_APP_TEST_DATABASE_URL` (AGENTS.md). The script also makes the base databases
when they're missing: `visualci_app_test`, and the one a `scripts/on-dev run` command's URL names. The test pool only
makes numbered copies, but `app/tests/hosts.rs` connects to the base itself. Name a story's base so it doesn't end in a
number (`visualci_app_test_sc10697`, not `visualci_app_test_10697`): a name ending in `_<number>` is a copy's, which the
hourly cleanup drops once it's 6 hours idle. Every other test database (a story's base, `visualci_app_test` itself, the
contention tests' `…_contention`) goes once it's 3 days idle, judged by its newest file; a later run makes its base
again. More than 300 VisualCI databases makes every run warn that the cleanup isn't keeping up.

## When they stop

A restart policy doesn't bring them back after every failure. On 6 Dec 2026 at 07:07 UTC docspring-dev ran out of
memory, the OOM killer took containerd, and Docker restarted with both containers marked as stopped by hand
("ShouldRestart failed, container will not be restarted ... hasBeenManuallyStopped=true"), so they stayed down. The
app's tests then failed with "the blob store isn't reachable" until someone started them by hand.

So `scripts/on-dev run`, before any command that uses the test database on docspring-dev (one naming `127.0.0.1:55433`
or a `DATABASE_URL`), runs `scripts/dev/test-services.sh` there. For each container, it checks that it answers
(`pg_isready -h 127.0.0.1 -p 55433`, `curl http://127.0.0.1:59000/minio/health/live`), then:

- **Answering:** it does nothing and prints nothing.
- **Stopped:** it runs `docker start`. The container, data and credentials are the same as before.
- **Running but not answering:** it waits up to 3 minutes and then runs `docker restart`. Postgres replaying its log
  after a crash, with hundreds of databases, can take that long, and a restart would only start the replay again.
- **Gone:** it runs `docker run` again with the image, command, data volume and credential variables recorded the last
  time it answered. Postgres is only run on its old volume, so its databases come back with it. If that volume is gone
  too, the script stops with an error rather than start an empty Postgres in its place.

It waits up to 3 minutes for each container to answer. If one still doesn't, it prints the container's last log lines
(without any line that could name a credential), and the run stops with an error naming the service. A broken service
then shows up at once, rather than as a puzzling test failure later.

One check runs at a time on the host (`flock` on the record's folder): a run that arrives during a recovery waits for
it rather than restart the container again.

The record is in `~/.config/visualci-test-services/<container>.env` for the user on-dev signs in as (root on
docspring-dev), mode 600 in a mode 700 folder. It's written only from a container that answers and has all its
credential variables, and a recorded volume never changes: a container someone recreated by hand on another volume
leaves the record alone and says so (delete the file to accept the new one). The credentials go to `docker run`
through an env file, so they never appear on a command line, and nothing prints them. To check by hand:

```sh
ssh docspring-dev.hs bash -s < scripts/dev/test-services.sh
```

If a container is gone and there's no record (a new host, or a deleted folder), the script says so. Set the container
up again with the image and port in the table above, then run the check once to record it. If Postgres's volume is
gone, its databases are too: run a new container on a new volume by hand (the tests make their own databases), then
delete the record so the check takes the new one.
