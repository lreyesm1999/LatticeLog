# Build the benchmark store from an existing Loghub-2.0 OpenStack.zip.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Archive,
    [Parameter(Mandatory)] [string] $OutputDirectory,
    [string] $Dotnet = 'dotnet',
    [string] $CliDll = (Join-Path $PSScriptRoot '../../src/LatticeLog.Cli/bin/Release/net10.0/latticelog.dll')
)

$ErrorActionPreference = 'Stop'
$zipPath = (Resolve-Path -LiteralPath $Archive).ProviderPath
$cliPath = (Resolve-Path -LiteralPath $CliDll).ProviderPath
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Choose a new output directory.' }
$folder = (New-Item -Path $OutputDirectory -ItemType Directory).FullName
$raw = Join-Path $folder 'OpenStack.log'
$store = Join-Path $folder 'store'
$zip = [IO.Compression.ZipFile]::OpenRead($zipPath)
try {
    $entry = $zip.GetEntry('OpenStack/OpenStack_full.log')
    if (!$entry) { throw 'OpenStack_full.log is missing from the archive.' }
    $reader = [IO.StreamReader]::new($entry.Open())
    try {
        $writer = [IO.StreamWriter]::new($raw, $false, [Text.UTF8Encoding]::new($false))
        try {
            $writer.NewLine = [string][char]10
            while ($null -ne ($line = $reader.ReadLine())) {
                # Strip Loghub's log-file column and put its timestamp in RFC 3339 form for raw import.
                $separator = $line.IndexOf(' ')
                if ($separator -ge 0 -and $line.Length - $separator - 1 -ge 23 -and $line[$separator + 11] -eq ' ') {
                    $timestamp = $line.Substring($separator + 1, 23).Replace(' ', 'T')
                    $writer.WriteLine($timestamp + 'Z' + $line.Substring($separator + 24))
                }
                else { $writer.WriteLine($line) }
            }
        }
        finally { $writer.Dispose() }
    }
    finally { $reader.Dispose() }
}
finally { $zip.Dispose() }

& $Dotnet $cliPath import $store $raw --format text | Out-Host
if ($LASTEXITCODE -ne 0) { throw 'OpenStack import failed.' }
Get-ChildItem -LiteralPath (Join-Path $store 'segments') -Filter '*.llog' | Sort-Object Name | Select-Object -ExpandProperty FullName
