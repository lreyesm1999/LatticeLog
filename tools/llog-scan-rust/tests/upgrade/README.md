# Upgrade and rollback test

`data_tokens_and_a_replica_of_the_previous_release_keep_working` in `tests/admin.rs` runs only when
`LATTICELOG_OLD_SERVER` names a `latticelog-server` built from the previous release. Without it, it prints
`skipped` and passes.

## What it checks

1. **The previous release writes the data.**
   - It runs a primary replicating to a replica.
   - It ingests into two namespaces: one with a token for every namespace, one with a token for a single namespace.
   - It takes a backup. All of this uses the tokens file of that release, which has no `replicate` scope.
2. **This build opens the same directories with the same tokens file.**
   - The records are all there, and namespace isolation still holds.
   - Producers resume, and duplicates are dropped.
   - The replica, started without `--replica`, stays `standalone` and keeps receiving.
   - The old namespaces are listed and can be administered.
   - A new backup verifies.
3. **Rollback: the previous release opens what this build wrote.** It counts the records and keeps ingesting.

## Running it locally

```sh
git worktree add ../previous v0.3.0-alpha.2
cargo build --features server-pilot --bin latticelog-server \
  --manifest-path ../previous/tools/llog-scan-rust/Cargo.toml --target-dir ../previous-target
LATTICELOG_OLD_SERVER=$PWD/../previous-target/debug/latticelog-server \
  cargo test --features server-pilot,encryption --test admin data_tokens_and_a_replica
```

CI runs this in the `upgrade` job. Move `PREVIOUS_RELEASE` there forward with each release.

## Not covered

- Backups taken by the previous release have no `BACKUP.json`, so the API cannot restore them. They are restored by
  hand (runbook).
- Rollback is only checked for data and tokens. Features of this release are ignored by the previous one:
  - `control.json`: managed tokens, quotas, jobs;
  - `ha.json`;
  - encrypted backups.
