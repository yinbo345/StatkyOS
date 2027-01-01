$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location (Join-Path $root 'StatkyTransfer')
try {
    npx --yes @tauri-apps/cli@2.13.1 build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw 'tauri build failed' }
    $built = Join-Path $root 'StatkyTransfer\src-tauri\target\release\statky-transfer.exe'
    Copy-Item -LiteralPath $built -Destination (Join-Path $root 'StatkyTransfer.exe') -Force
    Write-Host "Built: $(Join-Path $root 'StatkyTransfer.exe')"
} finally {
    Pop-Location
}
