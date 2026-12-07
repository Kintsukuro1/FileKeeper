$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $projectRoot "target\debug\filekeeper.exe"

Push-Location $projectRoot
try {
    cargo build
    $serve = Start-Process -FilePath $exe -ArgumentList "serve" -PassThru -NoNewWindow
    try {
        & $exe watch
    }
    finally {
        Stop-Process -Id $serve.Id -Force -ErrorAction SilentlyContinue
    }
}
finally {
    Pop-Location
}
