# Installs flexctl, Flexdrum's command-line tool, from the latest release on Windows 10 1809 or
# later (x64 or ARM64), for the current user, from PowerShell:
#
#   irm https://github.com/narrowstacks/flexdrum/releases/latest/download/install.ps1 | iex
#
# It installs to %LOCALAPPDATA%\Programs\flexctl (set FLEXCTL_INSTALL_DIR to choose) and adds
# that folder to the user PATH. Afterwards `flexctl self-update` keeps it current. The download
# is checked against the SHA-256 in the release's flexctl.json, and self-update checks each later
# version's release signature. The Flexdrum installer also installs flexctl; this is for
# machines that want only the command line.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $base = if ($env:FLEXCTL_RELEASE_URL) { $env:FLEXCTL_RELEASE_URL } else { 'https://github.com/narrowstacks/flexdrum/releases/latest/download' }

    $arch = try { [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() } catch { $env:PROCESSOR_ARCHITECTURE }
    $platform = if ($arch -match 'Arm64') { 'windows-arm64' } else { 'windows-x64' }

    $manifest = Invoke-RestMethod "$base/flexctl.json"
    $file = $manifest.files.$platform
    if (-not $file) { throw "The latest release has no flexctl for $platform." }

    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) "flexctl-$([System.Guid]::NewGuid())"
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Downloading flexctl $($manifest.version) for $platform"
        $zip = Join-Path $tmp $file.name
        Invoke-WebRequest "$base/$($file.name)" -OutFile $zip -UseBasicParsing
        $got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
        if ($got -ne $file.sha256) { throw "$($file.name) is damaged (SHA-256 $got, expected $($file.sha256))." }
        Expand-Archive $zip (Join-Path $tmp 'x')
        $exe = Join-Path $tmp 'x\flexctl.exe'
        if (-not (Test-Path $exe)) { throw "$($file.name) has no flexctl.exe in it." }
        & $exe --version | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'The downloaded flexctl does not run on this machine.' }

        $dir = if ($env:FLEXCTL_INSTALL_DIR) { $env:FLEXCTL_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\flexctl' }
        New-Item -ItemType Directory -Force $dir | Out-Null
        $target = Join-Path $dir 'flexctl.exe'
        # A running flexctl.exe cannot be overwritten, only renamed; it is deleted on its next run.
        if (Test-Path $target) {
            Remove-Item "$target.old" -Force -ErrorAction SilentlyContinue
            Rename-Item $target 'flexctl.exe.old'
        }
        Copy-Item $exe $target
        Write-Host "Installed $(& $target --version) to $target"

        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not (($userPath -split ';') -contains $dir)) {
            $newPath = if ($userPath) { "$userPath;$dir" } else { $dir }
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
            Write-Host "Added $dir to your PATH; open a new terminal to use flexctl."
        }
        Write-Host 'Update it later with: flexctl self-update'
    } finally {
        Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
