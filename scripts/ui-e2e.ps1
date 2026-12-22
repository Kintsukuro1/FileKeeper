param(
    [switch]$NoBuild,
    [int]$Port = 8810,
    [int]$EdgePort = 9224,
    [string]$ArtifactsDir = ""
)

$ErrorActionPreference = "Stop"

$project = Split-Path -Parent $PSScriptRoot
$harness = Join-Path $PSScriptRoot "ui-e2e.cjs"
$edgeCandidates = @(
    $env:EDGE_PATH,
    "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    "C:\Program Files\Microsoft\Edge\Application\msedge.exe"
) | Where-Object { $_ -and (Test-Path $_) }
$edgePath = $edgeCandidates | Select-Object -First 1
if (-not $edgePath) {
    throw "No encontré Microsoft Edge. Definí EDGE_PATH."
}

$base = Join-Path ([IO.Path]::GetTempPath()) ("filekeeper-ui-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
if ($ArtifactsDir) {
    $shots = Join-Path $ArtifactsDir "shots"
} else {
    $shots = Join-Path $base "shots"
}
New-Item -ItemType Directory -Force -Path $shots | Out-Null

Remove-Item Env:\FILEKEEPER_DATA_DIR -ErrorAction SilentlyContinue
Remove-Item Env:\FILEKEEPER_DOWNLOADS_ROOT -ErrorAction SilentlyContinue
Remove-Item Env:\FILEKEEPER_RECURSIVE -ErrorAction SilentlyContinue
Remove-Item Env:\FILEKEEPER_STABLE_SECONDS -ErrorAction SilentlyContinue
Remove-Item Env:\FILEKEEPER_DUPLICATE_POLICY -ErrorAction SilentlyContinue
Remove-Item Env:\FILEKEEPER_SUSPICIOUS_POLICY -ErrorAction SilentlyContinue

function Wait-Until([scriptblock]$Condition, [string]$What, [int]$Seconds = 20) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 250
    }
    throw "Timeout esperando: $What"
}

function Run-Scenario([string]$Mode, [int]$ScenarioPort, [int]$ScenarioEdgePort) {
    $scenario = Join-Path $base $Mode
    $data = Join-Path $scenario "data"
    $root = Join-Path $scenario "Descargas"
    New-Item -ItemType Directory -Force -Path $data, $root | Out-Null
    $env:FILEKEEPER_DATA_DIR = $data
    $settings = @{ downloads_root = $root; recursive = $false } | ConvertTo-Json
    Set-Content -Path (Join-Path $data "settings.json") -Value $settings -Encoding ASCII

    $serverLog = Join-Path $scenario "server.log"
    $serverErr = Join-Path $scenario "server.err.log"
    $exe = Join-Path $project "target\release\filekeeper.exe"
    $serverArgs = @($Mode, "--port", "$ScenarioPort")
    if ($Mode -eq "start") { $serverArgs += "--no-open" }
    $server = Start-Process -FilePath $exe -ArgumentList $serverArgs -PassThru `
        -RedirectStandardOutput $serverLog -RedirectStandardError $serverErr
    $browser = $null
    try {
        Wait-Until { Test-Path (Join-Path $data "token") } "token $Mode" 20
        Wait-Until {
            try { (Invoke-RestMethod "http://127.0.0.1:$ScenarioPort/health" -TimeoutSec 2).status -eq "ok" } catch { $false }
        } "health $Mode" 20

        $profile = Join-Path $scenario "edge-profile"
        New-Item -ItemType Directory -Force -Path $profile | Out-Null
        $browser = Start-Process -FilePath $edgePath -ArgumentList @(
            "--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check",
            "--remote-allow-origins=*", "--remote-debugging-port=$ScenarioEdgePort",
            "--user-data-dir=$profile", "--window-size=1280,900", "about:blank"
        ) -PassThru -RedirectStandardOutput (Join-Path $scenario "edge.log") `
            -RedirectStandardError (Join-Path $scenario "edge.err.log")

        Wait-Until {
            try { (Invoke-RestMethod "http://127.0.0.1:$ScenarioEdgePort/json/version" -TimeoutSec 2).Browser } catch { $false }
        } "CDP $Mode" 25

        $env:UI_MODE = $Mode
        $env:UI_BASE = "http://127.0.0.1:$ScenarioPort"
        $env:UI_ROOT = $root
        $env:UI_DATA = $data
        $env:UI_SHOT_DIR = $shots
        $env:UI_EDGE_PORT = "$ScenarioEdgePort"

        $previousPreference = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        & node $harness
        $harnessExit = $LASTEXITCODE
        $ErrorActionPreference = $previousPreference
        if ($harnessExit -ne 0) { throw "el harness UI falló en modo $Mode" }
        Write-Output "SCENARIO $Mode OK"
    }
    catch {
        Write-Output "SCENARIO $Mode FALLÓ: $($_.Exception.Message)"
        if (Test-Path $serverLog) { Get-Content $serverLog -Tail 20 }
        if (Test-Path $serverErr) { Get-Content $serverErr -Tail 20 }
        Write-Output "Artefactos en $base"
        throw
    }
    finally {
        if ($browser -and -not $browser.HasExited) {
            $previousPreference = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            & taskkill.exe /PID $browser.Id /T /F 2>$null | Out-Null
            $ErrorActionPreference = $previousPreference
        }
        if ($server -and -not $server.HasExited) {
            Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
        }
        Remove-Item Env:\UI_MODE -ErrorAction SilentlyContinue
        Remove-Item Env:\UI_BASE -ErrorAction SilentlyContinue
        Remove-Item Env:\UI_ROOT -ErrorAction SilentlyContinue
        Remove-Item Env:\UI_DATA -ErrorAction SilentlyContinue
        Remove-Item Env:\UI_SHOT_DIR -ErrorAction SilentlyContinue
        Remove-Item Env:\UI_EDGE_PORT -ErrorAction SilentlyContinue
    }
}

Push-Location $project
try {
    if (-not $NoBuild) {
        $previousPreference = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        & cargo build --release
        $buildExit = $LASTEXITCODE
        $ErrorActionPreference = $previousPreference
        if ($buildExit -ne 0) { throw "falló cargo build --release" }
    }
    Run-Scenario "serve" $Port $EdgePort
    Run-Scenario "start" ($Port + 1) ($EdgePort + 1)
    Write-Output "UI E2E OK. Capturas en $shots"
}
finally {
    Remove-Item Env:\FILEKEEPER_DATA_DIR -ErrorAction SilentlyContinue
    Pop-Location
}
