# Running latticelog-server as a service

There are two different things called "service" in LatticeLog; keep them apart:

| | per-user service | central server |
|---|---|---|
| executable | `latticelog` (`latticelog setup`, `latticelog service install`) | `latticelog-server` |
| who | one developer, their own logs | a team, applications ship over the network |
| listens | 127.0.0.1 only | HTTPS on the network |
| docs | [install](../guides/install.md) | this page, [quickstart](../guides/quickstart-server.md) |

## Linux (systemd)

As root, with the executable in a system path:

```bash
install -m 0755 latticelog-server-linux-x64 /usr/local/bin/latticelog-server
useradd --system --no-create-home --shell /usr/sbin/nologin latticelog      # or let install create it
mkdir -p /var/lib/latticelog && chown latticelog:latticelog /var/lib/latticelog
sudo -u latticelog latticelog-server init --data /var/lib/latticelog       # prints the admin token once
latticelog-server install --data /var/lib/latticelog                        # writes the unit, enables and starts it
```

`install --dry-run` prints the unit without changing anything. The unit runs as the `latticelog` user with
`NoNewPrivileges`, `ProtectSystem=strict` (only the data folder writable), `ProtectHome`, `PrivateTmp`, restarts on
failure and gives the server 60 s to stop cleanly. Then:

```bash
latticelog-server status --data /var/lib/latticelog     # health over TLS, trusting the self-signed certificate
latticelog-server logs -f                               # journalctl -u latticelog-server
latticelog-server restart | stop | start
latticelog-server uninstall                             # removes the unit; the data folder is kept
latticelog-server uninstall --purge-data /var/lib/latticelog --confirm /var/lib/latticelog   # also deletes the data
```

**Verified so far:** the unit's content (unit test), `install --dry-run` and `uninstall`'s confirmation rule.
Installing on a real systemd host is not yet run by CI; treat it as a preview.

## Windows

`latticelog-server-win-x64.msi` installs the server as the Windows service `LatticeLogServer` with a setup wizard;
`latticelog-server install --data <dir>` registers the same service from a terminal opened as administrator. Both
are described in [LatticeLog Server on Windows](windows-server.md).

## macOS

Not implemented: `install` answers that it works on Linux and Windows only (exit code 1). The server runs in the
foreground (`latticelog-server serve --data <dir>`); a launchd integration is pending
(`docs/deploy/onboarding-program.md`). Use the container image for an unattended server.
