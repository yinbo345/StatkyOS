param(
    [string]$Folder = "",
    [int]$Port = 8765
)
$exe = Join-Path $PSScriptRoot 'StatkyTransfer.exe'
if (!(Test-Path -LiteralPath $exe)) {
    throw 'StatkyTransfer.exe not found. Run tools\build-transfer.ps1 first.'
}
$appArgs = @()
if ($Folder) {
    $Folder = $Folder.Trim().Trim('"')
    if (Test-Path -LiteralPath $Folder -PathType Leaf) {
        $Folder = Split-Path -Parent $Folder
    }
    if (Test-Path -LiteralPath $Folder -PathType Container) {
        $appArgs += $Folder
    }
}
if ($Port -gt 0) {
    $appArgs += @('--port', "$Port")
}
Start-Process -FilePath $exe -ArgumentList $appArgs
