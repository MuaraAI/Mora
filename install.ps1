# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
param(
    [string]$Version = $(if ($env:MORA_VERSION) { $env:MORA_VERSION } else { "latest" }),
    [string]$InstallDir = $(if ($env:MORA_INSTALL_DIR) { $env:MORA_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Programs\Mora\bin" }),
    [string]$ReleaseBaseUrl = $env:MORA_RELEASE_BASE_URL,
    [string]$Repo = $(if ($env:MORA_REPO) { $env:MORA_REPO } else { "MuaraAI/Mora" }),
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$TargetExe = Join-Path $InstallDir "mora.exe"

if ($Uninstall) {
    if (Test-Path $TargetExe) {
        Remove-Item -Force $TargetExe
        Write-Host "Removed $TargetExe"
    } else {
        Write-Host "Mora is not installed at $TargetExe"
    }
    exit 0
}

$Arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($Arch -eq [System.Runtime.InteropServices.Architecture]::Arm64) {
    Write-Warning "Native Windows ARM64 builds are not published yet; falling back to x86_64 Windows binary (requires x64 emulation on ARM64)."
}

if ($Version -eq "latest") {
    if ($ReleaseBaseUrl) {
        throw "Explicit -Version is required when -ReleaseBaseUrl is specified."
    }
    $LatestUrl = "https://github.com/$Repo/releases/latest"
    $Req = [System.Net.HttpWebRequest]::Create($LatestUrl)
    $Req.Method = "HEAD"
    $Req.AllowAutoRedirect = $true
    $Resp = $Req.GetResponse()
    $FinalUri = $Resp.ResponseUri.AbsoluteUri
    $Resp.Close()
    $Version = ($FinalUri.TrimEnd('/') -split '/')[-1]
    if (-not $Version -or $Version -eq "latest") {
        throw "Failed to resolve latest release tag from $LatestUrl"
    }
}

if ($Version.StartsWith("v")) {
    $VerNum = $Version.Substring(1)
} else {
    $VerNum = $Version
    $Version = "v$Version"
}

$Asset = "mora-$VerNum-x86_64-pc-windows-msvc.zip"
if ($ReleaseBaseUrl) {
    $Base = "$($ReleaseBaseUrl.TrimEnd('/'))/$Version"
} else {
    $Base = "https://github.com/$Repo/releases/download/$Version"
}

$AssetUrl = "$Base/$Asset"
$SumsUrl = "$Base/SHA256SUMS.txt"

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("mora-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"

    Write-Host "Installing Mora $Version (x86_64-pc-windows-msvc) into $InstallDir..."
    Invoke-WebRequest -UseBasicParsing -Uri $AssetUrl -OutFile $ZipPath
    Invoke-WebRequest -UseBasicParsing -Uri $SumsUrl -OutFile $SumsPath

    $ExpectedHash = $null
    foreach ($Line in Get-Content $SumsPath) {
        $Parts = $Line -split '\s+'
        if ($Parts.Length -ge 2) {
            $Name = $Parts[1].TrimStart('*')
            if ($Name -eq $Asset) {
                $ExpectedHash = $Parts[0].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $ExpectedHash) {
        throw "Checksum entry for $Asset not found in SHA256SUMS.txt"
    }

    $ActualHash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualHash -ne $ExpectedHash) {
        throw "SHA-256 mismatch for $Asset (expected $ExpectedHash, got $ActualHash)"
    }
    Write-Host "Verified SHA-256: $ActualHash"

    $UnpackDir = Join-Path $TmpDir "unpack"
    Expand-Archive -Path $ZipPath -DestinationPath $UnpackDir -Force
    $SrcExe = Join-Path $UnpackDir "mora.exe"
    if (-not (Test-Path $SrcExe)) {
        throw "Archive $Asset did not contain mora.exe"
    }

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -Force $SrcExe $TargetExe
    foreach ($RtName in @("mora-rt.exe", "mora-rt-slim.exe")) {
        $RtSrc = Join-Path $UnpackDir $RtName
        if (Test-Path $RtSrc) {
            $RtDst = Join-Path $InstallDir $RtName
            Copy-Item -Force $RtSrc $RtDst
            Write-Host "Installed runtime: $RtDst"
        }
    }

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $PathEntries = @()
    if ($UserPath) {
        $PathEntries = $UserPath -split ';' | Where-Object { $_ -ne '' }
    }
    $NormTarget = $InstallDir.TrimEnd('\').ToLowerInvariant()
    $AlreadyPresent = $false
    foreach ($Entry in $PathEntries) {
        if ($Entry.TrimEnd('\').ToLowerInvariant() -eq $NormTarget) {
            $AlreadyPresent = $true
            break
        }
    }
    if (-not $AlreadyPresent) {
        $NewUserPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewUserPath, "User")
        Write-Host "Added $InstallDir to your User PATH."
    }

    if (-not (($env:Path -split ';') | Where-Object { $_.TrimEnd('\').ToLowerInvariant() -eq $NormTarget })) {
        $env:Path = "$InstallDir;$env:Path"
    }

    Write-Host "Installed: $TargetExe"
    & $TargetExe --version
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $TmpDir
}
