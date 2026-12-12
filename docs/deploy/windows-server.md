# LatticeLog Server on Windows

`latticelog-server-win-x64.msi` installs the central server as a Windows service with a setup wizard. It is the
Windows counterpart of `latticelog-server install` on Linux ([services](services.md)). For one developer's own logs,
the per-user `latticelog-win-x64.msi` is the right installer instead ([install](../guides/install.md)).

## Install with the wizard

Download `latticelog-server-win-x64.msi` from the [releases](distribution.md) and open it. It asks for administrator
rights, because it installs a service.

1. **Welcome** and **License** (MIT).
2. **Program folder**: `C:\Program Files\LatticeLog Server` by default.
3. **Server settings**:
   - **Data folder**: `C:\ProgramData\LatticeLog Server` by default. Logs, settings (`server.toml`) and the
     certificate live there. Choose a disk with plenty of space.
   - **Port**: 7400.
   - **Let other computers connect**: off by default, and then the server listens on `http://127.0.0.1:<port>`, for
     this computer only. On, it listens on `https://0.0.0.0:<port>` with a self-signed certificate that names this
     computer, and opens the port in Windows Firewall. Browsers warn about that certificate until you trust it or
     configure your own ([TLS](tls.md)).
4. **Install**.
5. **Finish**: *Open the console to create the first administrator* opens the console in your browser with the
   one-time setup code already filled in. Create the administrator there and **store the token it shows**: it is not
   shown again.

Windows may show "Windows protected your PC" (SmartScreen) for the MSI: the installer is not code-signed yet.
Check the download against `SHA256SUMS` or its build attestation before you choose *Run anyway*
([distribution](distribution.md)).

## What it sets up

| | |
|---|---|
| program | `C:\Program Files\LatticeLog Server\latticelog-server.exe`, on the system PATH |
| service | `LatticeLogServer` ("LatticeLog Server"): starts with Windows, runs as `NT AUTHORITY\LocalService` (no administrator rights, no password), restarts after a failure (10 s), stops cleanly on Stop and on shutdown |
| data folder | only SYSTEM, Administrators, the service account (modify) and the user who installed it (read, for the setup code) have access; nothing is inherited from ProgramData |
| server log | `<data folder>\logs\server.log`, moved to `server.log.1` past 10 MiB |
| Start menu | *LatticeLog Server console*, a link to the console |
| firewall | with remote access only: an inbound rule *LatticeLog Server* for the port |

No admin token is created during installation: nobody would see it. Until the first administrator exists, the
server writes a one-time setup code (valid one hour) to `setup-code` in the data folder. If it expired, or you skipped
the finish page, run in a terminal opened as administrator:

```powershell
latticelog-server open-console --data "C:\ProgramData\LatticeLog Server"
latticelog-server setup-code --data "C:\ProgramData\LatticeLog Server" --new
```

## Unattended installation

The wizard's settings are properties of the MSI:

```powershell
msiexec /i latticelog-server-win-x64.msi /qn PORT=7400 REMOTEACCESS=1 DATAFOLDER="D:\LatticeLog\" /l*v install.log
```

`DATAFOLDER` ends with a backslash. After an unattended install, finish the setup with `open-console` as above, or
stop the service and run `latticelog-server init --data <dir>` to get an admin token in the terminal.

## Running it

```powershell
latticelog-server status --data "C:\ProgramData\LatticeLog Server"     # health; trusts the self-signed certificate
latticelog-server logs --data "C:\ProgramData\LatticeLog Server" -f    # the server log
latticelog-server restart                                               # also stop, start (as administrator)
```

`sc query LatticeLogServer` and the *Services* app show the same service.

**Changing settings**: backups, S3 copies and keys, storage tiers and replication are set in the console, **Admin →
Configuration**, which validates them, writes `server.toml`, keeps the S3 keys and the replica token in the secret
store (DPAPI-encrypted in `secrets\` of the data folder, never in `server.toml`) and restarts the service for you
([administration](../operations/administration.md#server-configuration-from-the-console), ADR-0018). The port, TLS
and encryption are still edited in `server.toml` in the data folder ([single-node](single-node.md)), then
`latticelog-server restart`. Secrets can also come from the environment (`*_FILE` variables on the service's registry
key `HKLM\SYSTEM\CurrentControlSet\Services\LatticeLogServer`, multi-string value `Environment`); those win over
the console's.

## Upgrades and uninstalling

- **Upgrade**: open the new MSI. It keeps the data folder, port and remote access of the installed version, skips the
  settings page, and never rewrites `server.toml`. The service is stopped during the upgrade.
- **Uninstall**: *Settings → Apps → LatticeLog Server*, or `msiexec /x latticelog-server-win-x64.msi`. It removes the
  service, the firewall rule, the PATH entry and the program files. **The data folder stays**: delete it yourself
  if you no longer need the logs.

## Without the installer

The same service, from a terminal opened as administrator, with `latticelog-server-win-x64.exe` wherever you keep it:

```powershell
latticelog-server init --data D:\LatticeLog --listen https://0.0.0.0:7400    # prints the admin token once
latticelog-server install --data D:\LatticeLog       # registers and starts LatticeLogServer; --dry-run shows the plan
latticelog-server uninstall                          # removes the service and its firewall rule; the data stays
```

`install` gives the data folder the same permissions as the MSI (without the installing user) and opens the firewall
port when `listen` is not loopback. The service runs the executable from where it was when you ran `install`: do not
move it afterwards.

## Verified

CI (`installer.yml` on pull requests, `release.yml` for every tag) installs the MSI on a clean Windows Server 2022
runner and checks the service, its account and automatic start, the data folder's permissions, the first-run setup
from the setup code, the restart after the server's process is killed, remote access over HTTPS with the firewall
rule, the uninstall (data kept), and `init`, `install`, `stop`, `start`, `restart`, `logs` and `uninstall` without
the installer. CI installs without the wizard (`/qn`): the wizard pages themselves and the finish page opening a
browser are not tested automatically.
