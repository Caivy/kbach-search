<#
Installs a built setup.exe silently into a fresh temp folder, checks the result,
uninstalls it, and checks that it is gone. Exits non-zero on any failure.

  powershell -File scripts/windows/smoke-installer.ps1 [-Installer dist/kbach-search-windows-x64-setup.exe]

The installer's registry key, Start Menu shortcut and Desktop shortcut have fixed
names, so this refuses to run on a machine that already has Kbach Search
installed. Run it on a clean machine or CI runner.
#>
param([string]$Installer)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
if (-not $Installer) { $Installer = Join-Path $repo 'dist\kbach-search-windows-x64-setup.exe' }
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\KbachSearch'
$shortcuts = @(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Kbach Search.lnk'),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Kbach Search.lnk')
)
$dir = Join-Path ([IO.Path]::GetTempPath()) ('kbach-smoke-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
$failures = 0

function Fail([string]$message) { Write-Host "FAIL: $message"; $script:failures++ }
function Pass([string]$message) { Write-Host "ok: $message" }
function Get-InstallLocation {
    $key = Get-ItemProperty -LiteralPath $uninstKey -ErrorAction SilentlyContinue
    if ($key) { return [string]$key.InstallLocation }
    return $null
}
function Test-SamePath([string]$a, [string]$b) { return $a.TrimEnd('\') -ieq $b.TrimEnd('\') }
function Invoke-Exe([string]$file, [string[]]$arguments) {
    return (Start-Process -FilePath $file -ArgumentList $arguments -Wait -PassThru).ExitCode
}

if (-not (Test-Path -LiteralPath $Installer -PathType Leaf)) { Write-Host "FAIL: installer not found: $Installer"; exit 1 }
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$version = (Select-String -Path (Join-Path $repo 'kbach-search\Cargo.toml') -Pattern '^version = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value

# Guard: never touch a real install.
$existing = Get-InstallLocation
if ($existing -and -not (Test-SamePath $existing $dir)) {
    Write-Host "REFUSED: HKCU Uninstall\KbachSearch already points at '$existing'. This smoke test installs and uninstalls Kbach Search and would disturb that install. Run it on a machine without Kbach Search installed."
    exit 2
}
foreach ($s in $shortcuts) {
    if (Test-Path -LiteralPath $s) { Write-Host "REFUSED: '$s' exists and the installer would replace it."; exit 2 }
}
if (Get-Process -Name 'kbach-search' -ErrorAction SilentlyContinue) {
    Write-Host 'REFUSED: kbach-search.exe is running, so setup would exit with code 5.'
    exit 2
}

$installed = $false
try {
    Write-Host "installing $Installer into $dir"
    # /D= must be last and unquoted.
    $code = Invoke-Exe $Installer @('/S', "/D=$dir")
    if ($code -ne 0) { throw "setup exited with $code" }
    $installed = $true
    Pass 'setup exit code 0'

    $manifest = Join-Path $dir 'install-manifest.txt'
    if (-not (Test-Path -LiteralPath $manifest)) { throw 'install-manifest.txt missing' }
    $owned = @(Get-Content -LiteralPath $manifest | Where-Object { $_ -like 'F|*' } | ForEach-Object { $_.Substring(2) })
    foreach ($f in @('kbach-search.exe', 'onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'DirectML.dll', 'pdfium.dll',
            'models\granite-r1-107m\model.onnx', 'models\granite-r1-107m\tokenizer.json', 'uninstall.exe')) {
        if (-not (Test-Path -LiteralPath (Join-Path $dir $f) -PathType Leaf)) { Fail "missing $f" }
    }
    $missing = @($owned | Where-Object { -not (Test-Path -LiteralPath (Join-Path $dir $_) -PathType Leaf) })
    if ($missing.Count) { Fail "manifest files missing: $($missing -join ', ')" } else { Pass "$($owned.Count) manifest files present" }

    $out = Join-Path $env:TEMP ('kbach-smoke-version-' + [guid]::NewGuid().ToString('N') + '.txt')
    $p = Start-Process -FilePath (Join-Path $dir 'kbach-search.exe') -ArgumentList '--version' -Wait -PassThru -NoNewWindow -RedirectStandardOutput $out
    $reported = (Get-Content -LiteralPath $out -Raw).Trim()
    Remove-Item -LiteralPath $out
    if ($p.ExitCode -ne 0 -or $reported -ne $version) { Fail "kbach-search.exe --version printed '$reported' (exit $($p.ExitCode)), expected $version" } else { Pass "--version $reported" }

    $key = Get-ItemProperty -LiteralPath $uninstKey -ErrorAction SilentlyContinue
    if (-not $key) { Fail 'Uninstall\KbachSearch key missing' }
    else {
        if ($key.DisplayVersion -ne $version) { Fail "DisplayVersion '$($key.DisplayVersion)', expected $version" } else { Pass "DisplayVersion $version" }
        if (-not (Test-SamePath $key.InstallLocation $dir)) { Fail "InstallLocation '$($key.InstallLocation)', expected $dir" } else { Pass 'InstallLocation matches' }
    }

    # _?= runs the uninstaller in place and waits; without it, it copies itself to temp and returns at once.
    $code = Invoke-Exe (Join-Path $dir 'uninstall.exe') @('/S', "_?=$dir")
    if ($code -ne 0) { throw "uninstall exited with $code" }
    $installed = $false
    Pass 'uninstall exit code 0'
    $left = @(Get-ChildItem -LiteralPath $dir -Recurse -Force | Where-Object { $_.Name -ne 'uninstall.exe' } | ForEach-Object FullName)
    if ($left.Count) { Fail "left behind: $($left -join ', ')" } else { Pass 'owned files removed (only the in-place uninstall.exe remains)' }
    if (Test-Path -LiteralPath $uninstKey) { Fail 'Uninstall\KbachSearch key still present' } else { Pass 'registry key removed' }
    foreach ($s in $shortcuts) { if (Test-Path -LiteralPath $s) { Fail "shortcut still present: $s" } }
}
catch {
    Fail $_.Exception.Message
}
finally {
    if ($installed -and (Test-Path -LiteralPath (Join-Path $dir 'uninstall.exe'))) {
        Invoke-Exe (Join-Path $dir 'uninstall.exe') @('/S', "_?=$dir") | Out-Null
    }
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
}

if ($failures) { Write-Host "smoke-installer: $failures failure(s)"; exit 1 }
Write-Host "PASS $Installer"
