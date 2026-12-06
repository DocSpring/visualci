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
`app/src/testing.rs` uses. Postgres's superuser isn't `visualci`: a test run names its database in
`VISUALCI_APP_TEST_DATABASE_URL` (AGENTS.md).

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
- **Running but not answering:** it runs `docker restart`.
- **Gone:** it runs `docker run` again with the image, command, data volume and credential variables recorded the last
  time it saw the container. Postgres gets its old volume back, so the databases survive.

It waits up to 60 seconds for each container to answer, and prints the container's last log lines if one still
doesn't. The run then stops with an error naming the service, so it never fails later with a puzzling test error.

The record is in `/root/.config/visualci-test-services/<container>.env` on docspring-dev (mode 600, in a mode 700
folder). It's rewritten on every check that finds the container, and the credentials go to `docker run` through an
env file. Nothing prints them. To check by hand:

```sh
ssh docspring-dev.hs bash -s < scripts/dev/test-services.sh
```

If a container is gone and there's no record (a new host, or a deleted folder), the script says so. Set the container
up again with the image and port in the table above, then run the check once to record it.
