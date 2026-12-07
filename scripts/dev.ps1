$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $projectRoot "target\debug\filekeeper.exe"

Push-Location $projectRoot
try {
    if (-not $env:FILEKEEPER_DATA_DIR) {
        $env:FILEKEEPER_DATA_DIR = Join-Path $projectRoot "data"
    }
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    cargo build
    $buildExit = $LASTEXITCODE
    $ErrorActionPreference = $previousPreference
    if ($buildExit -ne 0) { throw "falló cargo build" }
    & $exe start --tray
}
finally {
    Pop-Location
}
