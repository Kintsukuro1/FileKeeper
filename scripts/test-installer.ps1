param(
    [string]$Setup = "",
    [string]$InstallDir = ""
)

$ErrorActionPreference = "Stop"
$project = Split-Path -Parent $PSScriptRoot
if (-not $Setup) {
    $Setup = Join-Path $project "dist\FileKeeper-0.1.0-setup.exe"
}
if (-not $InstallDir) {
    $InstallDir = Join-Path ([IO.Path]::GetTempPath()) ("filekeeper-install-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
}
if (-not (Test-Path $Setup)) {
    throw "No existe el instalador: $Setup"
}
if (Test-Path $InstallDir) {
    throw "El directorio de prueba ya existe: $InstallDir"
}

$setupProcess = Start-Process -FilePath $Setup -Wait -PassThru -ArgumentList @(
    "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOICONS",
    "/TASKS=", "/DIR=$InstallDir"
)
if ($setupProcess.ExitCode -ne 0) {
    throw "El instalador terminó con código $($setupProcess.ExitCode)"
}

$exe = Join-Path $InstallDir "filekeeper.exe"
if (-not (Test-Path $exe)) {
    throw "El instalador no copió filekeeper.exe"
}
$launcher = Join-Path $InstallDir "launch-filekeeper.vbs"
if (-not (Test-Path $launcher)) {
    throw "El instalador no copió launch-filekeeper.vbs"
}
$version = & $exe --version
if ($LASTEXITCODE -ne 0) {
    throw "El ejecutable instalado no responde --version"
}
Write-Output "INSTALADO: $version ($((Get-Item $exe).Length) bytes)"

$uninstaller = Join-Path $InstallDir "unins000.exe"
if (-not (Test-Path $uninstaller)) {
    throw "El instalador no creó el desinstalador"
}
$uninstallProcess = Start-Process -FilePath $uninstaller -Wait -PassThru -ArgumentList @(
    "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"
)
if ($uninstallProcess.ExitCode -ne 0) {
    throw "El desinstalador terminó con código $($uninstallProcess.ExitCode)"
}
Start-Sleep -Seconds 1
if (Test-Path $InstallDir) {
    throw "El desinstalador dejó archivos de programa en $InstallDir"
}
Write-Output "DESINSTALADO: $InstallDir limpio"
Write-Output "INSTALLER OK"
