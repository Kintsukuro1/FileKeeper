$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $projectRoot "target\debug\filekeeper.exe"

Push-Location $projectRoot
try {
    cargo build
    & $exe start
}
finally {
    Pop-Location
}
