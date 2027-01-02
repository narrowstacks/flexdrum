# Builds the Windows release for one architecture: flexdrum.exe, flexctl.exe and flexdrum-host.exe (signed when a
# certificate is set up) with WinSparkle.dll, in dist\Flexdrum-<version>-windows-<arch>-setup.exe
# (Inno Setup 7), flexctl.exe alone in dist\flexctl-<version>-windows-<arch>.zip, the function
# names for crash reports in dist\symbols-<version>-windows-<arch>.zip, and the signed
# dist\install.ps1. See docs/releasing.md.
#
#   pwsh tools\release\windows.ps1 -Arch x64      (or arm64)
#
# Needs Visual Studio Build Tools (C++ workload, and the ARM64 tools for -Arch arm64), the
# Windows SDK (signtool) and Inno Setup 7 (winget install JRSoftware.InnoSetup).
#
# Signing happens when one of these is set, and is skipped with a warning otherwise (the same
# variables as deep-field's release):
#   WINDOWS_SIGN_PFX_B64, WINDOWS_SIGN_PFX_PASSWORD     a code signing certificate (.pfx, base64)
#   AZURE_SIGNING_ENDPOINT, AZURE_SIGNING_ACCOUNT, AZURE_SIGNING_PROFILE
#                                                      Azure Artifact Signing, authenticated with
#                                                      AZURE_TENANT_ID, AZURE_CLIENT_ID and
#                                                      AZURE_CLIENT_SECRET
# Our three programs, the setup and its uninstaller are signed (tools\release\sign.ps1);
# WinSparkle.dll keeps its maker's signature.
[CmdletBinding()]
param([ValidateSet("x64", "arm64")][string]$Arch = "x64")
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root

function Step($text) { Write-Host "==> $text" -ForegroundColor Cyan }

function Invoke-Checked {
    param([string]$Exe, [string[]]$Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') failed ($LASTEXITCODE)" }
}

function Read-Env($path) {
    $vars = @{}
    foreach ($line in Get-Content $path) {
        if ($line -match '^\s*([A-Za-z0-9_]+)=(.*)$') { $vars[$Matches[1]] = $Matches[2].Trim() }
    }
    $vars
}

function Find-Iscc {
    foreach ($base in $env:ProgramFiles, ${env:ProgramFiles(x86)}, "$env:LOCALAPPDATA\Programs") {
        $p = Join-Path $base 'Inno Setup 7\ISCC.exe'
        if (Test-Path $p) { return $p }
    }
    throw 'Inno Setup 7 not found (winget install JRSoftware.InnoSetup)'
}

$pins = Read-Env "tools\release\pins.env"
$update = Read-Env "packaging\update.env"
# A key already in the environment wins (test builds with a throwaway key).
if ($env:FLEXDRUM_UPDATE_KEY) { $update.FLEXDRUM_UPDATE_KEY = $env:FLEXDRUM_UPDATE_KEY }
if ($update.FLEXDRUM_UPDATE_KEY) {
    $env:FLEXDRUM_UPDATE_BASE = if ($env:FLEXDRUM_UPDATE_BASE) { $env:FLEXDRUM_UPDATE_BASE } else { $update.FLEXDRUM_UPDATE_BASE }
    $env:FLEXDRUM_UPDATE_KEY = $update.FLEXDRUM_UPDATE_KEY
} else {
    Write-Warning "packaging\update.env has no FLEXDRUM_UPDATE_KEY; building without an updater"
    Remove-Item Env:FLEXDRUM_UPDATE_BASE, Env:FLEXDRUM_UPDATE_KEY -ErrorAction SilentlyContinue
}

$triple = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$version = (cargo pkgid -p flexdrum) -replace '.*[#@]', ''
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$deps = Join-Path $target "release-deps"
$stage = Join-Path $target "release-stage-$Arch"

function Get-WinSparkle {
    New-Item -ItemType Directory -Force $deps | Out-Null
    $zip = Join-Path $deps "WinSparkle-$($pins.WINSPARKLE_VERSION).zip"
    if (-not (Test-Path $zip)) {
        Invoke-WebRequest "https://github.com/vslavik/winsparkle/releases/download/v$($pins.WINSPARKLE_VERSION)/WinSparkle-$($pins.WINSPARKLE_VERSION).zip" -OutFile $zip
    }
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $pins.WINSPARKLE_SHA256) {
        Remove-Item $zip
        throw "WinSparkle $($pins.WINSPARKLE_VERSION) download has the wrong SHA-256 ($hash)"
    }
    $out = Join-Path $deps "WinSparkle-$($pins.WINSPARKLE_VERSION)"
    if (-not (Test-Path $out)) { Expand-Archive $zip $out }
    Join-Path $out "WinSparkle-$($pins.WINSPARKLE_VERSION)"
}

# Signs with tools\release\sign.ps1, which Inno Setup also runs for the uninstaller.
$signScript = Join-Path $PSScriptRoot 'sign.ps1'
function Invoke-Sign([string[]]$files) { & $signScript @files }
$signing = [bool]($env:WINDOWS_SIGN_PFX_B64 -or $env:AZURE_SIGNING_ENDPOINT)

Step "Building flexdrum, flexctl and flexdrum-host $version for $triple"
Invoke-Checked cargo @('build', '--profile', 'dist', '--locked', '-p', 'flexdrum', '-p', 'flexctl', '-p', 'flexdrum-host', '--target', $triple)

Step "Staging in $stage"
$ws = Get-WinSparkle
$wsArch = if ($Arch -eq "arm64") { "ARM64" } else { "x64" }
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage, dist | Out-Null
Copy-Item "$target\$triple\dist\flexdrum.exe", "$target\$triple\dist\flexctl.exe", "$target\$triple\dist\flexdrum-host.exe" $stage
Copy-Item "$ws\$wsArch\Release\WinSparkle.dll" $stage
Copy-Item "$ws\COPYING" (Join-Path $stage 'WinSparkle-LICENSE.txt')
Invoke-Sign @((Join-Path $stage 'flexdrum.exe'), (Join-Path $stage 'flexctl.exe'), (Join-Path $stage 'flexdrum-host.exe'))

# The function names for crash reports: the .pdb files of this build. Each program names its .pdb
# by a GUID, which must also be in the file. Rust writes a - in a program's name as _ in the .pdb's.
$latin1 = [Text.Encoding]::GetEncoding(28591)
$pdbs = foreach ($p in 'flexdrum', 'flexctl', 'flexdrum-host') {
    $name = $p -replace '-', '_'
    $pdb = "$target\$triple\dist\$name.pdb"
    $exeText = $latin1.GetString([IO.File]::ReadAllBytes((Resolve-Path "$target\$triple\dist\$p.exe")))
    $pdbText = $latin1.GetString([IO.File]::ReadAllBytes((Resolve-Path $pdb)))
    $match = [regex]::Match($exeText, "RSDS([\s\S]{16})[\s\S]{4}$name\.pdb")
    if (-not $match.Success) { throw "$p.exe does not name its .pdb" }
    if ($pdbText.IndexOf($match.Groups[1].Value, [StringComparison]::Ordinal) -lt 0) { throw "$pdb does not match $p.exe" }
    if ($pdbText.IndexOf('flexdrum_session', [StringComparison]::Ordinal) -lt 0) { throw "$pdb has no function names" }
    $pdb
}
$symbolsZip = "dist\symbols-$version-windows-$Arch.zip"
Remove-Item $symbolsZip -ErrorAction SilentlyContinue
Compress-Archive $pdbs $symbolsZip

# flexctl on its own, for `flexctl self-update` and packaging/install/install.ps1;
# tools/release/flexctl.py adds the update signature when publishing.
$cliZip = "dist\flexctl-$version-windows-$Arch.zip"
Remove-Item $cliZip -ErrorAction SilentlyContinue
Compress-Archive (Join-Path $stage 'flexctl.exe') $cliZip

# The flexctl install script, signed: a downloaded copy carries the internet mark, and
# PowerShell's default RemoteSigned policy runs it only with a signature (`irm ... | iex` is not
# checked). The release publishes this copy; any change to the file after signing breaks it.
Copy-Item 'packaging\install\install.ps1' 'dist\install.ps1' -Force
Invoke-Sign @('dist\install.ps1')

Step 'Building the installer'
$isccArgs = @('/Q', "/DAppVersion=$version", "/DArch=$Arch", "/DSourceDir=$(Resolve-Path $stage)")
if ($signing) {
    # Inno Setup signs the uninstaller it embeds (unins000.exe, else UAC shows "Unknown
    # publisher" when removing Flexdrum) and the setup itself, through the same script. It puts the
    # quoted file name for $f and a quote for $q; the signing variables reach the script through
    # the environment.
    $shell = (Get-Process -Id $PID).Path
    $isccArgs += '/Sflexdrum=$q' + $shell + '$q -NoProfile -ExecutionPolicy Bypass -File $q' + $signScript + '$q $f'
    $isccArgs += '/DSign'
}
Invoke-Checked (Find-Iscc) ($isccArgs + @('packaging\windows\flexdrum.iss'))
$setup = "dist\Flexdrum-$version-windows-$Arch-setup.exe"
if (-not $signing) { Invoke-Sign @($setup) }
Step "Wrote $setup"
