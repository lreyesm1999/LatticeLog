# Tests the server's Windows installer and its Windows service on a clean machine, as administrator:
#   1. install (this computer only), check the service, data folder, permissions, first-run setup and recovery;
#   2. uninstall, check that the service, program files and PATH entry are gone and the data stays;
#   3. install with remote access into another data folder: HTTPS with the self-signed certificate, firewall rule;
#   4. without the installer: `latticelog-server init`, `install`, `stop`, `start`, `restart`, `logs`, `uninstall`.
# For CI runners (installer.yml, release.yml): it registers services and firewall rules, so do not run it on your
# own machine.
#   pwsh scripts/test-server-msi.ps1 -Msi dist\latticelog-server-win-x64.msi -Exe dist\latticelog-server-win-x64.exe -Version 0.3.0-alpha.6
param(
    [Parameter(Mandatory)][string]$Msi,
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Version,
    [string]$LogDir = $env:RUNNER_TEMP
)
$ErrorActionPreference = 'Stop'
if (-not $LogDir) { $LogDir = [IO.Path]::GetTempPath() }
$Msi = (Resolve-Path $Msi).Path
$Exe = (Resolve-Path $Exe).Path
$installDir = Join-Path $env:ProgramFiles 'LatticeLog Server'
$installedExe = Join-Path $installDir 'latticelog-server.exe'
$defaultData = Join-Path $env:ProgramData 'LatticeLog Server'
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'LatticeLog Server console.url'
$service = 'LatticeLogServer'
$failures = [Collections.Generic.List[string]]::new()

function Check([string]$what, [bool]$ok) {
    Write-Host ("  [{0}] {1}" -f $(if ($ok) { 'ok' } else { 'FAIL' }), $what)
    if (-not $ok) { $failures.Add($what) }
}
function Invoke-Msiexec([string[]]$argv, [string]$log) {
    $p = Start-Process msiexec -ArgumentList ($argv + @('/qn', '/l*v', "`"$log`"")) -Wait -PassThru
    if (Test-Path $log) { Get-Content $log -Encoding Unicode | Select-String 'WixQuietExec64:' | ForEach-Object { Write-Host ('    ' + $_.Line.Trim()) } }
    return $p.ExitCode
}
function MachinePathHas([string]$d) {
    [bool](([Environment]::GetEnvironmentVariable('Path', 'Machine') -split ';') | Where-Object { $_.TrimEnd('\') -ieq $d.TrimEnd('\') })
}
function ServiceInfo { Get-CimInstance Win32_Service -Filter "Name='$service'" }
function WaitFor([scriptblock]$condition, [int]$seconds = 30) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) { if (& $condition) { return $true }; Start-Sleep -Milliseconds 500 }
    return [bool](& $condition)
}
function Get-Json([string]$url) {
    try { Invoke-RestMethod -Uri $url -TimeoutSec 5 } catch { $null }
}
function HasSid($acl, [string]$sid) {
    [bool]($acl.Access | Where-Object { try { $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value -eq $sid } catch { $false } })
}
function ShowLog([string]$data) {
    $log = Join-Path $data 'logs\server.log'
    if (Test-Path $log) { Write-Host "  --- $log"; Get-Content $log -Tail 30 | ForEach-Object { Write-Host "    $_" } }
}

# ---------------------------------------------------------------------------------------------------------------
Write-Host "1. Install for this computer only (port 17400): $Msi"
$code = Invoke-Msiexec @('/i', "`"$Msi`"", 'PORT=17400') (Join-Path $LogDir 'msi-server-install.log')
Check "msiexec /i exit code 0 (got $code)" ($code -eq 0)
Check "$installedExe exists" (Test-Path $installedExe)
if (Test-Path $installedExe) {
    $reported = & $installedExe --version
    Check "latticelog-server --version is '$Version' (got '$reported')" ($reported -eq "latticelog-server $Version")
}
$info = ServiceInfo
Check 'service LatticeLogServer exists' ($null -ne $info)
if ($info) {
    Check "service starts automatically (got $($info.StartMode))" ($info.StartMode -eq 'Auto')
    Check "service runs as LocalService (got $($info.StartName))" ($info.StartName -match 'LocalService')
}
Check 'service is running' (WaitFor { (Get-Service $service -ErrorAction SilentlyContinue).Status -eq 'Running' })
Check 'install folder is on the system PATH' (MachinePathHas $installDir)
Check 'Start menu shortcut to the console exists' (Test-Path $shortcut)
$toml = Join-Path $defaultData 'server.toml'
Check 'server.toml was written' (Test-Path $toml)
if (Test-Path $toml) { Check 'listen is http://127.0.0.1:17400' ((Get-Content $toml -Raw) -match 'listen = "http://127\.0\.0\.1:17400"') }
$health = $null
$healthy = WaitFor { $script:health = Get-Json 'http://127.0.0.1:17400/v1/health'; $null -ne $script:health }
Check 'GET /v1/health answers' $healthy
$setup = Get-Json 'http://127.0.0.1:17400/v1/setup'
Check 'first-run setup is required (no admin token was created)' ($setup -and $setup.required -eq $true)
Check 'setup code was written' (Test-Path (Join-Path $defaultData 'setup-code'))
$acl = Get-Acl $defaultData
Check 'data folder does not inherit (ProgramData lets every user read)' $acl.AreAccessRulesProtected
Check 'data folder: LocalService may write' (HasSid $acl 'S-1-5-19')
Check 'data folder: no access for Users' (-not (HasSid $acl 'S-1-5-32-545'))
Check 'server log is written' (WaitFor { (Test-Path (Join-Path $defaultData 'logs\server.log')) -and ((Get-Content (Join-Path $defaultData 'logs\server.log') -Raw) -match 'started as the LatticeLogServer Windows service') } 10)
$opened = & $installedExe open-console --data $defaultData --no-open --json | ConvertFrom-Json
Check 'open-console finds the setup code' ($opened.setup_required -and $opened.setup_code_included)
# Finish the first-run setup as the console would.
$code1 = (& $installedExe setup-code --data $defaultData --json | ConvertFrom-Json).code
$token = (Invoke-RestMethod -Method Post -Uri 'http://127.0.0.1:17400/v1/setup' -ContentType 'application/json' -Body (@{ code = $code1 } | ConvertTo-Json)).token
Check 'POST /v1/setup creates the first administrator' ([bool]$token)
$whoami = try { Invoke-RestMethod -Uri 'http://127.0.0.1:17400/v1/whoami' -Headers @{ Authorization = "Bearer $token" } } catch { $null }
Check 'the new admin token works' ($null -ne $whoami)
# Recovery: a server that dies is restarted by the service control manager (first action: restart after 10 s).
$before = (ServiceInfo).ProcessId
Stop-Process -Id $before -Force
Check 'the service is restarted after its process dies' (WaitFor { $i = ServiceInfo; $i.State -eq 'Running' -and $i.ProcessId -ne $before -and $i.ProcessId -ne 0 } 40)
Check 'it answers again after the restart' (WaitFor { $null -ne (Get-Json 'http://127.0.0.1:17400/v1/health') } 30)
Check 'the administrator survived the restart' ((Get-Json 'http://127.0.0.1:17400/v1/setup').required -eq $false)
ShowLog $defaultData

# ---------------------------------------------------------------------------------------------------------------
Write-Host "2. Uninstall"
$code = Invoke-Msiexec @('/x', "`"$Msi`"") (Join-Path $LogDir 'msi-server-uninstall.log')
Check "msiexec /x exit code 0 (got $code)" ($code -eq 0)
Check 'service LatticeLogServer is gone' ($null -eq (ServiceInfo))
Check 'program files are gone' (-not (Test-Path $installedExe))
Check 'install folder is off the system PATH' (-not (MachinePathHas $installDir))
Check 'Start menu shortcut is gone' (-not (Test-Path $shortcut))
Check 'the data folder stays (server.toml, control.json)' ((Test-Path $toml) -and (Test-Path (Join-Path $defaultData 'control.json')))

# ---------------------------------------------------------------------------------------------------------------
$remoteData = Join-Path $LogDir 'llog-remote-data'
Write-Host "3. Install with remote access (port 17401) into $remoteData"
$code = Invoke-Msiexec @('/i', "`"$Msi`"", 'PORT=17401', 'REMOTEACCESS=1', "DATAFOLDER=`"$remoteData\`"") (Join-Path $LogDir 'msi-server-remote.log')
Check "msiexec /i exit code 0 (got $code)" ($code -eq 0)
Check 'service is running' (WaitFor { (Get-Service $service -ErrorAction SilentlyContinue).Status -eq 'Running' })
$remoteToml = Join-Path $remoteData 'server.toml'
Check 'listen is https://0.0.0.0:17401 with the self-signed certificate' ((Test-Path $remoteToml) -and ((Get-Content $remoteToml -Raw) -match 'listen = "https://0\.0\.0\.0:17401"') -and ((Get-Content $remoteToml -Raw) -match 'self-signed'))
Check 'the certificate names this computer' ((Get-Content $remoteToml -Raw) -match [regex]::Escape($env:COMPUTERNAME))
$rule = Get-NetFirewallRule -DisplayName 'LatticeLog Server' -ErrorAction SilentlyContinue
Check 'firewall rule LatticeLog Server exists' ($null -ne $rule)
if ($rule) { Check 'firewall rule opens TCP 17401' ((($rule | Get-NetFirewallPortFilter).LocalPort) -contains '17401') }
Check 'answers over HTTPS, trusting only its certificate (latticelog-server status)' (WaitFor { & $installedExe status --data $remoteData *> $null; $LASTEXITCODE -eq 0 })
ShowLog $remoteData
$code = Invoke-Msiexec @('/x', "`"$Msi`"") (Join-Path $LogDir 'msi-server-remote-uninstall.log')
Check "msiexec /x exit code 0 (got $code)" ($code -eq 0)
Check 'firewall rule is gone' ($null -eq (Get-NetFirewallRule -DisplayName 'LatticeLog Server' -ErrorAction SilentlyContinue))
Check 'service is gone' ($null -eq (ServiceInfo))

# ---------------------------------------------------------------------------------------------------------------
$cliData = Join-Path $LogDir 'llog-cli-data'
Write-Host "4. The service without the installer: $Exe"
& $Exe init --data $cliData --listen http://127.0.0.1:17402 --no-admin | Out-Host
Check 'init --no-admin exit code 0' ($LASTEXITCODE -eq 0)
& $Exe install --data $cliData --dry-run | Out-Host
Check 'install --dry-run changes nothing' ($LASTEXITCODE -eq 0 -and $null -eq (ServiceInfo))
& $Exe install --data $cliData | Out-Host
Check 'install exit code 0' ($LASTEXITCODE -eq 0)
Check 'service runs as LocalService' ((ServiceInfo).StartName -match 'LocalService')
Check 'answers (latticelog-server status)' (WaitFor { & $Exe status --data $cliData *> $null; $LASTEXITCODE -eq 0 })
& $Exe stop | Out-Host
Check 'stop: the service is stopped' ($LASTEXITCODE -eq 0 -and (Get-Service $service).Status -eq 'Stopped')
Check 'stop: the server stopped cleanly' ((Get-Content (Join-Path $cliData 'logs\server.log') -Raw) -match '=== .* stopped ===')
& $Exe start | Out-Host
Check 'start: the service is running' ($LASTEXITCODE -eq 0 -and (Get-Service $service).Status -eq 'Running')
& $Exe restart | Out-Host
Check 'restart exit code 0' ($LASTEXITCODE -eq 0)
$logs = & $Exe logs --data $cliData
Check 'logs prints the server log' ((($logs -join "`n") -match 'started as the LatticeLogServer Windows service'))
& $Exe uninstall | Out-Host
Check 'uninstall exit code 0' ($LASTEXITCODE -eq 0)
Check 'service is gone' ($null -eq (ServiceInfo))
Check 'data folder stays' (Test-Path (Join-Path $cliData 'server.toml'))
& $Exe service-run --data $cliData *> $null
Check 'service-run outside the service control manager fails' ($LASTEXITCODE -ne 0)

if ($failures.Count -gt 0) {
    Write-Host "`n$($failures.Count) check(s) failed:"
    $failures | ForEach-Object { Write-Host "  - $_" }
    exit 1
}
Write-Host "`nAll checks passed."
# Explicitly: the last native command above (service-run) fails on purpose, and pwsh would report its exit code.
exit 0
