$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$backend = Join-Path $projectRoot "backend"

Push-Location $backend
try {
    uv run uvicorn filekeeper.main:app --reload --port 8765
}
finally {
    Pop-Location
}
