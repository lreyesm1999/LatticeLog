# PowerShell 7. Both engines receive the same explicit, ordered list of sealed segments.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string[]] $Segments,
    [Parameter(Mandatory)] [string] $RustExe,
    [string] $Dotnet = 'dotnet',
    [string] $DotnetBenchDll = (Join-Path $PSScriptRoot '../../benchmarks/LatticeLog.Benchmarks/bin/Release/net10.0/LatticeLog.Benchmarks.dll'),
    [ValidateRange(0, 24)] [int] $MinLevel = 17,
    [string] $Since = '-',
    [string] $Until = '-',
    [ValidateRange(1, 1000000)] [int] $Iterations = 101,
    [ValidateRange(1, 64)] [int] $Workers = 1,
    [string] $IndexedStore,
    [string] $Affinity,
    [switch] $RustFirst
)

$ErrorActionPreference = 'Stop'
$paths = @($Segments | ForEach-Object { (Resolve-Path -LiteralPath $_).ProviderPath })
$scanArgs = @("$MinLevel", $Since, $Until, "$Iterations", "$Workers")

function Invoke-Scan([string] $Executable, [string[]] $Arguments) {
    $launch = [Diagnostics.ProcessStartInfo]::new($Executable)
    $launch.UseShellExecute = $false
    $launch.CreateNoWindow = $true
    $launch.RedirectStandardOutput = $true
    $launch.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $launch.ArgumentList.Add($argument) }

    $process = [Diagnostics.Process]::Start($launch)
    try {
        if ($Affinity) { $process.ProcessorAffinity = [intptr][Convert]::ToInt64($Affinity, 16) }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $peak = 0L
        while (!$process.WaitForExit(10)) {
            $process.Refresh()
            try { $peak = [Math]::Max($peak, $process.PeakWorkingSet64) }
            catch [InvalidOperationException] { if (!$process.HasExited) { throw } }
        }
        if ($process.ExitCode -ne 0) { throw "$Executable exited with code $($process.ExitCode): $($stderr.Result)" }
        $summary = ConvertFrom-Json -InputObject $stdout.Result
        $peakMiB = if ($peak -gt 0) { [Math]::Round($peak / 1MB, 1) } else { $null }
        $summary | Add-Member -NotePropertyName sampled_peak_mib -NotePropertyValue $peakMiB -PassThru
    }
    finally { $process.Dispose() }
}

$rustPath = (Resolve-Path -LiteralPath $RustExe).ProviderPath
$dotnetArgs = @((Resolve-Path -LiteralPath $DotnetBenchDll).ProviderPath, 'scan')
if ($IndexedStore) {
    $dotnetArgs += @('--indexed') + $scanArgs + @((Resolve-Path -LiteralPath $IndexedStore).ProviderPath)
    $rustArgs = @('--indexed') + $scanArgs + $paths
}
else {
    $dotnetArgs += $scanArgs + $paths
    $rustArgs = $scanArgs + $paths
}
if ($RustFirst) {
    $rust = Invoke-Scan $rustPath $rustArgs
    $net = Invoke-Scan $Dotnet $dotnetArgs
}
else {
    $net = Invoke-Scan $Dotnet $dotnetArgs
    $rust = Invoke-Scan $rustPath $rustArgs
}
if ((!$IndexedStore -and $net.scanned -ne $rust.scanned) -or $net.matched -ne $rust.matched -or $net.digest -ne $rust.digest) {
    throw 'Rust and .NET returned different projected results.'
}
@($net, $rust)
