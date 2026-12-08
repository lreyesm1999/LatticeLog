# S3 test storage

`tests/admin.rs` checks remote backups (`--remote-backup`) against a real S3-compatible server. Those tests run
only when `LATTICELOG_TEST_S3` is set; otherwise they print `skipped` and pass.

`seaweedfs-s3.json` is the SeaweedFS S3 identity file used by the tests and CI. Its keys are test values that
only work against that disposable container. With an identity configured, SeaweedFS checks every SigV4
signature, so a request signed wrongly fails.

```sh
docker network create llog-s3net
docker run -d --name llog-seaweed --network llog-s3net -v "$PWD/tests/s3:/cfg:ro" \
  chrislusf/seaweedfs:latest server -dir=/data -s3 -s3.config=/cfg/seaweedfs-s3.json -ip.bind=0.0.0.0

# in a container on the same network (or use localhost with -p 8333:8333 -p 8888:8888):
export LATTICELOG_TEST_S3=http://llog-seaweed:8333
export LATTICELOG_TEST_S3_FILER=http://llog-seaweed:8888
export AWS_ACCESS_KEY_ID=llog-test-access AWS_SECRET_ACCESS_KEY=llog-test-secret-not-for-production
cargo test --features server-pilot,encryption --test admin
```

`LATTICELOG_TEST_S3_FILER` is the SeaweedFS filer for the same data. The tests use it, without credentials, to
overwrite and delete objects behind the server's back (fault injection). Each test writes under its own prefix in the
bucket `latticelog-tests`. The tests were written against SeaweedFS 4.57 and not run against other S3
implementations.
