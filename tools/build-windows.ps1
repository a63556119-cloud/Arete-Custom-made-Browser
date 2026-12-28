# Run from the source root in a normal Windows PowerShell session.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or ![Environment]::Is64BitOperatingSystem) {
    throw 'This build requires Windows x64.'
}
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    $manifest = 'desktop/Source/Cargo.toml'
    $target = 'x86_64-pc-windows-msvc'
    $build = Join-Path $root 'desktop\Source\target'
    $output = Join-Path $root ('dist\check-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    $release = Join-Path $output 'Arete-Web'
    $exe = Join-Path $release 'Arete-Web.exe'
    $zip = Join-Path $output 'Arete-Web-Windows-x64.zip'
    & cargo test --manifest-path $manifest --target-dir $build --locked
    if ($LASTEXITCODE -ne 0) { throw 'Launcher tests failed. No package created.' }
    & cargo build --manifest-path $manifest --target-dir $build --target $target --locked --release
    if ($LASTEXITCODE -ne 0) { throw 'Launcher build failed. Check the MSVC tools and Windows SDK.' }
    New-Item -ItemType Directory -Path $release | Out-Null
    Copy-Item -LiteralPath (Join-Path $build "$target\release\arete-desktop.exe") -Destination $exe
    Copy-Item -LiteralPath 'desktop\Home' -Destination (Join-Path $release 'Home') -Recurse
    Copy-Item -LiteralPath 'desktop\README.md' -Destination $release
    $test = Start-Process -FilePath $exe -ArgumentList '--self-test' -Wait -PassThru
    if ($test.ExitCode -ne 0) { throw 'Self-test failed. Check the launcher message. No ZIP created.' }
    Compress-Archive -LiteralPath $release -DestinationPath $zip
    Write-Host 'Launcher self-test passed. Windows browsing checks are still required.'
    Write-Host "Release ZIP SHA-256: $((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash)"
    Write-Host "Package: dist\$(Split-Path -Leaf $output)\Arete-Web-Windows-x64.zip"
} finally {
    Pop-Location
}
