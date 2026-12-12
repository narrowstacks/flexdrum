# Signs Windows programs for the release: tools\release\windows.ps1 runs it for flexdrum.exe and
# flexctl.exe, and Inno Setup runs it (SignTool in packaging\windows\flexdrum.iss) for the setup
# and the uninstaller inside it. The signing variables are described at the top of windows.ps1;
# with none set, it warns and signs nothing.
#
#   pwsh tools\release\sign.ps1 <file>...
[CmdletBinding()]
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$files)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$deps = Join-Path $target "release-deps"
New-Item -ItemType Directory -Force $deps | Out-Null

function Step($text) { Write-Host "==> $text" -ForegroundColor Cyan }

function Invoke-Checked {
    param([string]$Exe, [string[]]$Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') failed ($LASTEXITCODE)" }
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
    Write-Warning "Not signing $($files | Split-Path -Leaf): no certificate is set up (see the top of tools\release\windows.ps1). SmartScreen will warn about unsigned builds."
}
