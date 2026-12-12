# Builds the Windows installer of the central server (latticelog-server-win-x64.msi) around latticelog-server.exe.
#   pwsh scripts/build-server-msi.ps1 -Exe tools/llog-scan-rust/target/release/latticelog-server.exe -Version 0.3.0-alpha.6
# Needs Windows and the .NET SDK, only because the WiX toolset is an MSBuild SDK (it comes from NuGet on the first build).
# The release workflow runs this for every tag and tests the result with scripts/test-server-msi.ps1.
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Version,   # the release version, as in the tag without its v (0.3.0-alpha.6)
    [string]$OutDir = 'artifacts/server-msi'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$project = Join-Path $root 'installer/windows-server/LatticeLog.Server.Installer.wixproj'
$Exe = (Resolve-Path $Exe).Path
if (-not [IO.Path]::IsPathRooted($OutDir)) { $OutDir = Join-Path $root $OutDir }

# Windows Installer versions are numeric: 0.3.0-alpha.6 → 0.3.0.6; 0.3.0 → 0.3.0.0.
if ($Version -notmatch '^v?(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z]+(?:\.(\d+))?)?(?:\+.*)?$') {
    throw "Version '$Version' is not major.minor.patch[-label.N]."
}
$msiVersion = '{0}.{1}.{2}.{3}' -f $Matches[1], $Matches[2], $Matches[3], ($(if ($Matches[4]) { $Matches[4] } else { 0 }))

# The license page shows LICENSE, converted to RTF.
$obj = Join-Path $root 'installer/windows-server/obj'
New-Item -ItemType Directory -Force $obj | Out-Null
$rtf = Join-Path $obj 'License.rtf'
$text = (Get-Content (Join-Path $root 'LICENSE') -Raw) -replace '\r\n', "`n"
$body = ($text.TrimEnd() -split "`n" | ForEach-Object { ($_ -replace '\\', '\\' -replace '\{', '\{' -replace '\}', '\}') + '\par' }) -join "`r`n"
Set-Content -Path $rtf -Encoding ascii -Value ("{\rtf1\ansi\deff0{\fonttbl{\f0 Segoe UI;}}\fs18`r`n" + $body + "`r`n}")

Write-Host "Building the MSI for LatticeLog Server $Version (installer version $msiVersion) from $Exe"
dotnet build $project -c Release -nologo -v:minimal `
    "-p:ProductVersion=$msiVersion" "-p:ExePath=$Exe" "-p:LicenseRtf=$rtf" "-p:OutputPath=$OutDir\"
if ($LASTEXITCODE -ne 0) { throw "dotnet build failed ($LASTEXITCODE)" }
$msi = Join-Path $OutDir 'latticelog-server-win-x64.msi'
if (-not (Test-Path $msi)) { throw "Expected $msi" }
Get-ChildItem $OutDir -Filter *.wixpdb | Remove-Item
Write-Host "Built $msi ($([math]::Round((Get-Item $msi).Length / 1MB, 1)) MB)"
