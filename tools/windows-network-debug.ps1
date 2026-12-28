# From the repository root: powershell.exe -NoProfile -File .\tools\windows-network-debug.ps1
# Only the Rust application implements arete-net. Never save unfiltered stderr.
$previous = $env:RUST_LOG
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $env:RUST_LOG = 'off'
    $name = 'arete-network-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff') + '.log'
    Write-Host "Starting Arete native diagnostics. Close the browser to finish. Output $name"
    # Merge in cmd before PowerShell 5.1 can wrap native stderr as ErrorRecords.
    & $env:ComSpec /d /c 'cargo run --locked -p arete-app --features arete-network/network-debug 2>&1 1>nul' |
        Where-Object { $_ -cmatch '^arete-net request=[0-9]+ hop=[0-9]+ elapsed_ms=[0-9]+ ' } |
        Set-Content -LiteralPath $name -Encoding UTF8
    if ($LASTEXITCODE -ne 0) {
        throw 'Build or launch failed. Run cargo build --locked -p arete-app --features arete-network/network-debug locally to inspect compiler errors.'
    }
    if (!(Test-Path -LiteralPath $name) -or (Get-Item -LiteralPath $name).Length -eq 0) {
        throw 'No diagnostic records captured. Verify that a page was opened in the native browser.'
    }
} finally {
    $env:RUST_LOG = $previous
    Pop-Location
}
