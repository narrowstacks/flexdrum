# Builds the Windows release for one architecture: flexdrum.exe and flexctl.exe (signed when a
# certificate is set up) with WinSparkle.dll, in dist\Flexdrum-<version>-windows-<arch>-setup.exe
# (Inno Setup 7), and flexctl.exe alone in dist\flexctl-<version>-windows-<arch>.zip. See
# docs/releasing.md.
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
# Our two programs and the setup are signed; WinSparkle.dll keeps its maker's signature.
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

# The newest Windows SDK folder holding all of `names` (signtool is not on PATH by default).
function Find-SdkBin([string[]]$names) {
    $root = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    $dirs = Get-ChildItem $root -Directory -ErrorAction SilentlyContinue | Where-Object Name -match '^\d+\.' |
        Sort-Object { [version]$_.Name } -Descending
    foreach ($d in $dirs) {
        $x64 = Join-Path $d.FullName 'x64'
        if (-not ($names | Where-Object { -not (Test-Path (Join-Path $x64 $_)) })) { return $x64 }
    }
    throw "No Windows SDK under $root has $($names -join ' and ') (install the Windows SDK)"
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

function Invoke-Sign([string[]]$files) {
    $signtool = Join-Path (Find-SdkBin @('signtool.exe')) 'signtool.exe'
    $common = @('sign', '/fd', 'SHA256', '/td', 'SHA256', '/d', 'Flexdrum', '/du', 'https://github.com/narrowstacks/flexdrum')
    if ($env:WINDOWS_SIGN_PFX_B64) {
        Step "Signing with the certificate: $($files | Split-Path -Leaf)"
        $pfx = Join-Path ([System.IO.Path]::GetTempPath()) "flexdrum-$([guid]::NewGuid()).pfx"
        [System.IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_SIGN_PFX_B64))
        try {
            Invoke-Checked $signtool ($common + @('/tr', 'http://timestamp.digicert.com', '/f', $pfx, '/p', $env:WINDOWS_SIGN_PFX_PASSWORD) + $files)
        } finally { Remove-Item $pfx -Force -ErrorAction SilentlyContinue }
    } elseif ($env:AZURE_SIGNING_ENDPOINT) {
        Step "Signing with Azure Artifact Signing: $($files | Split-Path -Leaf)"
        $client = Join-Path $deps 'signing-client'
        if (-not (Test-Path $client)) {
            $nupkg = Join-Path $deps 'signing-client.zip'
            Invoke-WebRequest 'https://www.nuget.org/api/v2/package/Microsoft.Trusted.Signing.Client' -OutFile $nupkg
            Expand-Archive $nupkg $client
        }
        $dlib = Get-ChildItem $client -Recurse -Filter 'Azure.CodeSigning.Dlib.dll' | Where-Object { $_.FullName -match '\\x64\\' } | Select-Object -First 1
        if (-not $dlib) { throw 'Azure.CodeSigning.Dlib.dll (x64) not found in the signing client package' }
        $metadata = Join-Path $deps 'signing-metadata.json'
        @{ Endpoint = $env:AZURE_SIGNING_ENDPOINT; CodeSigningAccountName = $env:AZURE_SIGNING_ACCOUNT
           CertificateProfileName = $env:AZURE_SIGNING_PROFILE } | ConvertTo-Json | Set-Content $metadata
        Invoke-Checked $signtool ($common + @('/tr', 'http://timestamp.acs.microsoft.com', '/dlib', $dlib.FullName, '/dmdf', $metadata) + $files)
    } else {
        Write-Warning "Not signing $($files | Split-Path -Leaf): no certificate is set up (see the top of this script). SmartScreen will warn about unsigned builds."
    }
}

Step "Building flexdrum and flexctl $version for $triple"
Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'flexdrum', '-p', 'flexctl', '--target', $triple)

Step "Staging in $stage"
$ws = Get-WinSparkle
$wsArch = if ($Arch -eq "arm64") { "ARM64" } else { "x64" }
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage, dist | Out-Null
Copy-Item "$target\$triple\release\flexdrum.exe", "$target\$triple\release\flexctl.exe" $stage
Copy-Item "$ws\$wsArch\Release\WinSparkle.dll" $stage
Copy-Item "$ws\COPYING" (Join-Path $stage 'WinSparkle-LICENSE.txt')
Invoke-Sign @((Join-Path $stage 'flexdrum.exe'), (Join-Path $stage 'flexctl.exe'))

# flexctl on its own, for `flexctl self-update` and packaging/install/install.ps1;
# tools/release/flexctl.py adds the update signature when publishing.
$cliZip = "dist\flexctl-$version-windows-$Arch.zip"
Remove-Item $cliZip -ErrorAction SilentlyContinue
Compress-Archive (Join-Path $stage 'flexctl.exe') $cliZip

Step 'Building the installer'
Invoke-Checked (Find-Iscc) @('/Q', "/DAppVersion=$version", "/DArch=$Arch", "/DSourceDir=$(Resolve-Path $stage)", 'packaging\windows\flexdrum.iss')
$setup = "dist\Flexdrum-$version-windows-$Arch-setup.exe"
Invoke-Sign @($setup)
Step "Wrote $setup"
