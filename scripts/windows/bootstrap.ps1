<#
Sets up this Windows machine to build Kbach Search, installing only what is missing.
Safe to rerun.

  powershell -ExecutionPolicy Bypass -File scripts/windows/bootstrap.ps1 [-Check]

Installs:
  - Visual Studio 2022 Build Tools with the C++ workload (VCTools), via winget.
    About 6 GB and one UAC prompt. Installed first, because rustup-init wants it.
  - Rust via rustup-init.exe for the current user (no admin), msvc host, minimal profile.
Reports only: Git Bash, 7-Zip, NSIS (packaging downloads a pinned NSIS when missing).

-Check only reports, and exits 1 when something to install is missing.
#>
param([switch]$Check)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

function Find-Msvc {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { return $null }
    $path = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($path) { return [string]$path }
    return $null
}

function Find-Cargo {
    $cmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $local = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $local) { return $local }
    return $null
}

function Find-First([string[]]$names, [string[]]$paths) {
    foreach ($n in $names) { $c = Get-Command $n -ErrorAction SilentlyContinue; if ($c) { return $c.Source } }
    foreach ($p in $paths) { if (Test-Path -LiteralPath $p) { return $p } }
    return $null
}

function Show([string]$name, $found, [string]$missing) {
    if ($found) { Write-Host ("ok       {0,-12} {1}" -f $name, $found) } else { Write-Host ("missing  {0,-12} {1}" -f $name, $missing) }
}

$msvc = Find-Msvc
$cargo = Find-Cargo
Show 'MSVC' $msvc 'VS 2022 Build Tools with the C++ workload'
Show 'Rust' $cargo 'rustup (user install)'
# Not plain `bash`: C:\Windows\System32\bash.exe is WSL.
$git = Get-Command git -ErrorAction SilentlyContinue
$gitBash = @("$env:ProgramFiles\Git\bin\bash.exe")
if ($git) { $gitBash = @((Join-Path (Split-Path (Split-Path $git.Source)) 'bin\bash.exe')) + $gitBash }
Show 'Git Bash' (Find-First @() $gitBash) 'install Git for Windows; the packaging scripts are bash'
Show '7-Zip' (Find-First @('7z') @("$env:ProgramFiles\7-Zip\7z.exe")) 'install 7-Zip (winget install 7zip.7zip)'
Show 'NSIS' (Find-First @('makensis') @("${env:ProgramFiles(x86)}\NSIS\makensis.exe")) 'optional: packaging downloads the pinned NSIS 3.11 zip'

if ($Check) {
    if ($msvc -and $cargo) { exit 0 }
    exit 1
}

if (-not $msvc) {
    $free = (Get-PSDrive ($env:SystemDrive.TrimEnd(':'))).Free / 1GB
    Write-Host ("Installing VS 2022 Build Tools (about 6 GB; {0:N1} GB free on {1}). Accept the UAC prompt." -f $free, $env:SystemDrive)
    winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --accept-package-agreements --accept-source-agreements `
        --override '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
    if ($LASTEXITCODE -ne 0) { throw "winget exited with $LASTEXITCODE" }
    if (-not (Find-Msvc)) { throw 'Build Tools installed, but vswhere does not report the MSVC x64 tools' }
}

if (-not $cargo) {
    $init = Join-Path ([IO.Path]::GetTempPath()) 'rustup-init.exe'
    Invoke-WebRequest -UseBasicParsing -Uri 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe' -OutFile $init
    & $init -y --default-host x86_64-pc-windows-msvc --profile minimal
    if ($LASTEXITCODE -ne 0) { throw "rustup-init exited with $LASTEXITCODE" }
    Remove-Item -LiteralPath $init
    Write-Host 'Rust installed. Open a new terminal so cargo is on PATH.'
}

Write-Host 'Ready. Build with: bash scripts/package-windows.sh'
