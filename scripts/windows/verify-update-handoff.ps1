#Requires -PSEdition Desktop
<#
Verify update wait, failure reporting, same-folder upgrade and restart against isolated NSIS setups.
See docs/windows-installer.md for requirements and behavior.

  powershell -File scripts/windows/verify-update-handoff.ps1 [-Cargo <cargo or a wrapper script>]
#>
param(
    [string]$Cargo = 'cargo',
    [string]$Makensis,
    [string]$VcRedist
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$cache = Join-Path $env:USERPROFILE '.cache\kbach-search'
$name = 'Kbach Search Handoff Test'
$uninstKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\KbachSearchHandoffTest'
$mutex = 'Local\kbach-search-handoff-test'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$name.lnk"
$work = Join-Path ([IO.Path]::GetTempPath()) ('kbach-handoff-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
$dir = Join-Path $work 'Kbach Search Handoff'
$log = Join-Path $work 'launches.txt'
$failures = 0

function Fail([string]$message) { Write-Host "FAIL: $message"; $script:failures++ }
function Pass([string]$message) { Write-Host "ok: $message" }

if (-not $Makensis) { $Makensis = $env:MAKENSIS }
if (-not $Makensis) { $Makensis = (Get-Command makensis -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source) }
if (-not $Makensis) { $Makensis = Join-Path $cache 'nsis\nsis-3.11\makensis.exe' }
if (-not (Test-Path -LiteralPath $Makensis)) { Write-Host "FAIL: makensis not found ($Makensis)"; exit 1 }
if (-not $VcRedist) { $VcRedist = $env:KBACH_VCREDIST }
if (-not $VcRedist) { $VcRedist = Join-Path $cache 'vc_redist\vc_redist.x64.exe' }
if (-not (Test-Path -LiteralPath $VcRedist)) { Write-Host "FAIL: vc_redist.x64.exe not found ($VcRedist)"; exit 1 }

# Setup installs the bundled VC++ runtime through a UAC prompt when the machine's is older; that
# would block a silent run, so refuse instead.
$vc = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64' -ErrorAction SilentlyContinue
$bundled = [Version](Get-Item -LiteralPath $VcRedist).VersionInfo.FileVersion
if (-not $vc -or $vc.Installed -ne 1 -or [Version]"$($vc.Major).$($vc.Minor).$($vc.Bld).$($vc.Rbld)" -lt $bundled) {
    Write-Host "REFUSED: the installed VC++ runtime is older than the bundled $bundled, so setup would ask for elevation."
    exit 2
}
if (Test-Path "HKCU:\$uninstKey") { Write-Host "REFUSED: HKCU\$uninstKey exists from an earlier run; delete it first."; exit 2 }

function New-Payload([string]$version, [string[]]$extra) {
    $payload = Join-Path $work "payload-$version"
    New-Item -ItemType Directory -Force -Path $payload | Out-Null
    # The stub app logs each start, `--version` from setup or a plain start, to KBACH_STUB_LOG.
    $class = 'Stub' + $version.Replace('.', '')
    Add-Type -OutputType WindowsApplication -OutputAssembly (Join-Path $payload 'kbach-search.exe') -TypeDefinition (@'
public static class STUB_NAME {
    public static int Main(string[] args) {
        string log = System.Environment.GetEnvironmentVariable("KBACH_STUB_LOG");
        if (!string.IsNullOrEmpty(log)) System.IO.File.AppendAllText(log, "launch:" + string.Join(" ", args) + "\r\n");
        return 0;
    }
}
'@ -replace 'STUB_NAME', $class)
    Set-Content -LiteralPath (Join-Path $payload 'VERSION.txt') -Value $version -NoNewline
    foreach ($file in $extra) { Set-Content -LiteralPath (Join-Path $payload $file) -Value $version }
    $files = @(Get-ChildItem -LiteralPath $payload -File | Sort-Object Name)
    $manifest = Join-Path $work "manifest-$version.txt"
    ($files | ForEach-Object { "F|$($_.Name)" }) -join "`r`n" | Set-Content -LiteralPath $manifest -NoNewline
    $nsh = Join-Path $work "files-$version.nsh"
    @('SetOutPath "$INSTDIR"') + ($files | ForEach-Object { "File `"$($_.FullName)`"" }) | Set-Content -LiteralPath $nsh
    $out = Join-Path $work "setup-$version.exe"
    & $Makensis -V2 "-DAPP_VERSION=$version" "-DOUT_FILE=$out" "-DFILES_NSH=$nsh" "-DMANIFEST_FILE=$manifest" `
        "-DVCREDIST=$VcRedist" -DFAST_COMPRESSION "-DAPP_NAME=$name" "-DUNINST_KEY=$uninstKey" `
        '-DRUN_VALUE=kbach-search-handoff-test' "-DAPP_MUTEX=$mutex" "-DAPP_DATA_DIR=$work\AppData" (Join-Path $repo 'packaging\windows\installer.nsi') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "makensis failed for $version" }
    return $out
}

function Invoke-HandoffTest([string]$test) {
    $env:KBACH_HANDOFF_SETUP = $setup2
    $env:KBACH_HANDOFF_DIR = $dir
    $env:KBACH_HANDOFF_MUTEX = $mutex
    & $Cargo test -p kbach-search --lib --locked "update::handoff::$test" '--' --ignored --exact | Out-Host
    return $LASTEXITCODE
}

# Setup starts the app without waiting for it, so its log line can land after setup exits.
function Get-Launches([int]$expected) {
    $deadline = (Get-Date).AddSeconds(10)
    do {
        $lines = @(if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log })
        if ($lines.Count -ge $expected) { break }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $deadline)
    Start-Sleep -Milliseconds 500
    if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log }
}

try {
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $env:KBACH_STUB_LOG = $log
    $setup1 = New-Payload '1.0.0' @('old-only.txt')
    $setup2 = New-Payload '2.0.0' @('new-in-2.txt')
    Pass 'built isolated setups 1.0.0 and 2.0.0'

    # /D= must be last and unquoted; Start-Process passes it as written.
    $p = Start-Process -FilePath $setup1 -ArgumentList '/S', "/D=$dir" -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "setup 1.0.0 exited with $($p.ExitCode)" }
    if ((Get-Content -LiteralPath (Join-Path $dir 'VERSION.txt') -Raw) -ne '1.0.0') { throw 'version 1.0.0 not installed' }
    Set-Content -LiteralPath (Join-Path $dir 'user-notes.txt') -Value 'kept'
    $launches = @(Get-Launches 1)
    if ($launches -join '|' -ne 'launch:--version') { Fail "a normal silent install started the app: $($launches -join ', ')" } else { Pass 'installed 1.0.0; a normal silent install does not start the app' }
    Remove-Item -LiteralPath $log

    if ((Invoke-HandoffTest 'setup_gives_up_without_changing_files_while_the_app_keeps_running') -ne 0) { Fail 'setup did not give up cleanly while the app kept running' }
    else { Pass 'setup waited, gave up with code 5 and changed nothing while the app kept running' }
    if ((Get-Content -LiteralPath (Join-Path $dir 'VERSION.txt') -Raw) -ne '1.0.0') { Fail 'version changed although setup gave up' }
    $launches = @(Get-Launches 1)
    if ($launches -join '|' -ne 'launch:--update-failed 5') { Fail "after giving up, setup should restart with its failure code: $($launches -join ', ')" } else { Pass 'after giving up, setup restarted the app with failure code 5' }
    if (Test-Path -LiteralPath $log) { Remove-Item -LiteralPath $log }

    if ((Invoke-HandoffTest 'setup_gives_up_without_changing_files_while_the_executable_is_locked') -ne 0) { Fail 'setup did not stop for a locked executable' }
    else { Pass 'setup stopped with code 5 while the executable was locked and the mutex was free' }
    $launches = @(Get-Launches 1)
    if ($launches -join '|' -ne 'launch:--update-failed 5') { Fail "locked-file failure did not restart with its failure code: $($launches -join ', ')" }
    if (Test-Path -LiteralPath $log) { Remove-Item -LiteralPath $log }

    if ((Invoke-HandoffTest 'setup_waits_for_the_app_to_quit_then_updates_its_folder') -ne 0) { Fail 'the handoff test failed' }
    else { Pass 'setup changed nothing while the app ran, then finished with code 0 once it quit' }
    if ((Get-Content -LiteralPath (Join-Path $dir 'VERSION.txt') -Raw) -ne '2.0.0') { Fail 'version 2.0.0 not installed in the same folder' } else { Pass "updated in place: $dir" }
    if (-not (Test-Path -LiteralPath (Join-Path $dir 'new-in-2.txt'))) { Fail 'new-in-2.txt missing' }
    if (Test-Path -LiteralPath (Join-Path $dir 'old-only.txt')) { Fail 'old-only.txt, owned by 1.0.0, was left behind' } else { Pass 'files only 1.0.0 owned were removed' }
    if ((Get-Content -LiteralPath (Join-Path $dir 'user-notes.txt') -Raw).Trim() -ne 'kept') { Fail 'a file setup does not own was lost' } else { Pass 'a file setup does not own was kept' }
    $key = Get-ItemProperty -LiteralPath "HKCU:\$uninstKey"
    if ($key.DisplayVersion -ne '2.0.0' -or $key.InstallLocation.TrimEnd('\') -ine $dir) { Fail "uninstall entry reads $($key.DisplayVersion) at '$($key.InstallLocation)'" }
    else { Pass 'uninstall entry: 2.0.0 at the same folder, spaces included' }
    $launches = @(Get-Launches 2)
    if ($launches -join '|' -ne 'launch:--version|launch:') { Fail "expected the setup scan then one restart: $($launches -join ', ')" } else { Pass 'setup restarted the updated app once' }
}
catch {
    Fail $_.Exception.Message
}
finally {
    Remove-Item Env:KBACH_STUB_LOG, Env:KBACH_HANDOFF_SETUP, Env:KBACH_HANDOFF_DIR, Env:KBACH_HANDOFF_MUTEX -ErrorAction SilentlyContinue
    if (Test-Path "HKCU:\$uninstKey") { Remove-Item -LiteralPath "HKCU:\$uninstKey" -Recurse }
    if (Test-Path -LiteralPath $shortcut) { Remove-Item -LiteralPath $shortcut }
    if (Test-Path -LiteralPath $work) {
        $cleanupPath = [IO.Path]::GetFullPath($work)
        $tempPath = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
        if ([IO.Path]::GetDirectoryName($cleanupPath) -ine $tempPath -or
            [IO.Path]::GetFileName($cleanupPath) -notmatch '^kbach-handoff-[0-9a-f]{12}$') {
            throw "Refusing to remove an unexpected handoff test path: $cleanupPath"
        }
        Remove-Item -LiteralPath $cleanupPath -Recurse -Force
    }
}

if ($failures) { Write-Host "verify-update-handoff: $failures failure(s)"; exit 1 }
Write-Host 'PASS update handoff'
