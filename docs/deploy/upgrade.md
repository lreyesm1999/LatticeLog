# Upgrading latticelog-server

Upgrades are manual: nothing upgrades a server by itself, and nothing should in production. Store format, event
references and producer acknowledgements carry over between versions; a version that changes them says so in the
CHANGELOG and in the release notes.

## Steps (container)

1. **Read the release notes** of every version between yours and the target (`CHANGELOG.md`).
2. **Back up** each namespace, with the server running (verified copies):
   `latticelog-server admin backups create <namespace>` (`LATTICELOG_ADMIN_TOKEN`, `LATTICELOG_CA_FILE` for a
   self-signed server), or the console's Operations. Also copy `server.key`, `control.json`, `server.toml` and `tls/`
   from the data folder; `server.key` signs cursors and is not in the namespace backups.
3. **Pin the new version**: change the image tag (`LATTICELOG_TAG=0.3.1` with the Compose files) instead of following
   `alpha`/`latest` in production.
4. **Replace the container**: `docker compose pull && docker compose up -d`. The old container gets SIGTERM and stops
   cleanly; the new one opens the same volume. Health turns `healthy` when it answers.
5. **Check**: `docker compose exec latticelog latticelog-server doctor` and a search in the console.

`deploy/quickstart-test.sh` replaces the container on the same volume and checks that records, tokens and the
certificate are kept; CI's `upgrade` job opens stores written by the previous release with the new binary.

## Executable or service

Stop the service (`latticelog-server stop` with systemd), replace the executable, start it again
(`latticelog-server start`), run `doctor`.

## Rollback: what is possible

- **Same format** (most releases): stop the new version and start the previous one on the same data folder.
- **After a version that changes the format**: going back is only possible by restoring the backups of step 2 into an
  empty data folder with the old version (`latticelog-server restore …`); records written after the upgrade are not
  in those backups. That is why step 2 is not optional.
- A replica (`docs/operations/replication.md`) is not a rollback: it follows the primary's writes.

There is no `latticelog-server upgrade` command yet: it would download, verify the signature, back up and switch
versions, and it is pending (`docs/deploy/onboarding-program.md`).

## Upgrading from images before 0.3

Images before 0.3 needed a tokens file at `/config/tokens.json` and a PFX at `/run/secrets/server.pfx`. They keep
working: when those files are mounted and no other tokens file or certificate is configured, the entry point uses
them, as before. New installations need neither (first-run setup, self-signed or PEM certificates).
