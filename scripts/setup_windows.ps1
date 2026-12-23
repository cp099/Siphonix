# Siphonix Fresh Installer & Auto-Updating Launcher Setup for Windows
# Developed by: Chirag P Patil (cp099)
# https://github.com/cp099/Siphonix
#
# One-line install (run in PowerShell):
#   irm https://raw.githubusercontent.com/cp099/Siphonix/main/scripts/setup_windows.ps1 | iex

$ErrorActionPreference = "Stop"

$Repo = "cp099/Siphonix"
$InstallDir = "$env:LOCALAPPDATA\Programs\Siphonix"
$DataDir = "$env:USERPROFILE\.siphonix"
$BinPath = "$InstallDir\siphonix.exe"
$IconPath = "$InstallDir\siphonix-icon.ico"
$LauncherPath = "$InstallDir\launch_siphonix.ps1"
$VersionFile = "$DataDir\installed_version"

Write-Host ""
Write-Host "  ███████╗██╗██████╗ ██╗  ██╗ ██████╗ ███╗   ██╗██╗██╗  ██╗" -ForegroundColor Cyan
Write-Host "  ██╔════╝██║██╔══██╗██║  ██║██╔═══██╗████╗  ██║██║╚██╗██╔╝" -ForegroundColor Cyan
Write-Host "  ███████╗██║██████╔╝███████║██║   ██║██╔██╗ ██║██║ ╚███╔╝ " -ForegroundColor Cyan
Write-Host "  ╚════██║██║██╔═══╝ ██╔══██║██║   ██║██║╚██╗██║██║ ██╔██╗ " -ForegroundColor Cyan
Write-Host "  ███████║██║██║     ██║  ██║╚██████╔╝██║ ╚████║██║██╔╝ ██╗" -ForegroundColor Cyan
Write-Host "  ╚══════╝╚═╝╚═╝     ╚═╝  ╚═╝ ╚═════╝ ╚═╝  ╚═══╝╚═╝╚═╝  ╚═╝" -ForegroundColor Cyan
Write-Host ""
Write-Host "  Siphonix Windows Setup — Matching macOS App Experience" -ForegroundColor White
Write-Host ""

# Ensure TLS 1.2 for GitHub downloads on older PowerShell 5.1
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Refresh-SessionPath {
    $machine = [Environment]::GetEnvironmentVariable("Path", "Machine")
    $user = [Environment]::GetEnvironmentVariable("Path", "User")
    $env:Path = "$machine;$user"
}

function Get-LatestReleaseTag {
    param([string]$Repository)
    try {
        $req = [System.Net.HttpWebRequest]::Create("https://github.com/$Repository/releases/latest")
        $req.AllowAutoRedirect = $false
        $req.Method = "HEAD"
        $req.Timeout = 8000
        $req.UserAgent = "Siphonix-Launcher"
        $resp = $req.GetResponse()
        $location = $resp.Headers["Location"]
        $resp.Close()
        if ($location -and $location -match "/releases/tag/([^/?#]+)") {
            return $Matches[1]
        }
    } catch {
        # HttpWebRequest throws on 3xx in some runtimes; inspect Response.Headers["Location"]
        if ($_.Exception.Response -and $_.Exception.Response.Headers["Location"]) {
            $loc = $_.Exception.Response.Headers["Location"]
            if ($loc -match "/releases/tag/([^/?#]+)") {
                return $Matches[1]
            }
        }
    }
    return $null
}

# 1. Create directories
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
New-Item -ItemType Directory -Path $DataDir -Force | Out-Null

# 2. Install yt-dlp and ffmpeg via winget if missing
Refresh-SessionPath
$hasWinget = [bool](Get-Command "winget" -ErrorAction SilentlyContinue)

if (-not (Get-Command "yt-dlp" -ErrorAction SilentlyContinue)) {
    Write-Host "  Installing yt-dlp via winget..." -ForegroundColor Cyan
    if ($hasWinget) {
        winget install --id yt-dlp.yt-dlp -e --accept-source-agreements --accept-package-agreements
        Refresh-SessionPath
    } else {
        Write-Host "  Warning: winget not found. Install 'App Installer' from Microsoft Store, then run: winget install yt-dlp.yt-dlp Gyan.FFmpeg" -ForegroundColor Yellow
    }
} else {
    Write-Host "  [OK] yt-dlp already installed" -ForegroundColor Green
}

if (-not (Get-Command "ffmpeg" -ErrorAction SilentlyContinue)) {
    Write-Host "  Installing ffmpeg via winget..." -ForegroundColor Cyan
    if ($hasWinget) {
        winget install --id Gyan.FFmpeg -e --accept-source-agreements --accept-package-agreements
        Refresh-SessionPath
    } else {
        Write-Host "  Warning: winget not found. Please install ffmpeg manually." -ForegroundColor Yellow
    }
} else {
    Write-Host "  [OK] ffmpeg already installed" -ForegroundColor Green
}

# 3. Download matching Siphonix terminal banner icon (.ico)
try {
    Write-Host "  Downloading Siphonix icon..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri "https://raw.githubusercontent.com/$Repo/main/assets/siphonix-icon.ico" -OutFile $IconPath -UseBasicParsing
    Write-Host "  [OK] Icon saved to $IconPath" -ForegroundColor Green
} catch {
    Write-Host "  Warning: Could not download icon (shortcut will use default icon)." -ForegroundColor Yellow
}

# 4. Write auto-updating launcher script (runs every time the icon is clicked)
$launcherContent = @'
$ErrorActionPreference = "Continue"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Host.UI.RawUI.WindowTitle = "Siphonix"
$Repo = "cp099/Siphonix"
$InstallDir = "$env:LOCALAPPDATA\Programs\Siphonix"
$DataDir = "$env:USERPROFILE\.siphonix"
$BinPath = "$InstallDir\siphonix.exe"
$VersionFile = "$DataDir\installed_version"

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
New-Item -ItemType Directory -Path $DataDir -Force | Out-Null

# Always refresh PATH so winget-installed yt-dlp & ffmpeg are visible
$machinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$env:Path = "$machinePath;$userPath;$InstallDir"

function Get-LatestTag {
    try {
        $req = [System.Net.HttpWebRequest]::Create("https://github.com/$Repo/releases/latest")
        $req.AllowAutoRedirect = $false
        $req.Method = "HEAD"
        $req.Timeout = 8000
        $req.UserAgent = "Siphonix-Launcher"
        $resp = $req.GetResponse()
        $loc = $resp.Headers["Location"]
        $resp.Close()
        if ($loc -and $loc -match "/releases/tag/([^/?#]+)") { return $Matches[1] }
    } catch {
        if ($_.Exception.Response -and $_.Exception.Response.Headers["Location"]) {
            $loc = $_.Exception.Response.Headers["Location"]
            if ($loc -match "/releases/tag/([^/?#]+)") { return $Matches[1] }
        }
    }
    return $null
}

$latestTag = Get-LatestTag
$currentTag = if (Test-Path $VersionFile) { (Get-Content $VersionFile -Raw).Trim() } else { "" }

if ($latestTag -and ((-not (Test-Path $BinPath)) -or ($latestTag -ne $currentTag))) {
    Write-Host "Updating Siphonix to $latestTag..." -ForegroundColor Cyan
    $asset = "siphonix-$latestTag-windows-x86_64.zip"
    $url = "https://github.com/$Repo/releases/download/$latestTag/$asset"
    $tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("siphonix-upd-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
    try {
        $zipPath = Join-Path $tmpDir $asset
        Invoke-WebRequest -Uri $url -OutFile $zipPath -UseBasicParsing -TimeoutSec 60
        Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force
        $extracted = Get-ChildItem -Path $tmpDir -Filter "siphonix.exe" -Recurse | Select-Object -First 1
        if ($extracted) {
            Copy-Item -Path $extracted.FullName -Destination $BinPath -Force
            Set-Content -Path $VersionFile -Value $latestTag -NoNewline
            Write-Host "Updated Siphonix to $latestTag!" -ForegroundColor Green
        }
    } catch {
        Write-Host "Could not download $latestTag (continuing with existing version if installed)." -ForegroundColor Yellow
    } finally {
        Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if (-not (Get-Command "yt-dlp" -ErrorAction SilentlyContinue) -or -not (Get-Command "ffmpeg" -ErrorAction SilentlyContinue)) {
    Write-Host ""
    Write-Host "Missing required tools (yt-dlp and/or ffmpeg)." -ForegroundColor Yellow
    Write-Host "Install them with: winget install yt-dlp.yt-dlp Gyan.FFmpeg" -ForegroundColor Cyan
    Write-Host ""
    Read-Host "Press Enter to close"
    exit 1
}

if (-not (Test-Path $BinPath)) {
    Write-Host ""
    Write-Host "Siphonix executable not found at $BinPath." -ForegroundColor Red
    Write-Host "Check your internet connection and re-run Siphonix." -ForegroundColor White
    Write-Host ""
    Read-Host "Press Enter to close"
    exit 1
}

Clear-Host
& $BinPath
'@
Set-Content -Path $LauncherPath -Value $launcherContent -Encoding UTF8

# 5. Pre-download latest siphonix.exe right now so first click opens instantly
$latestTag = Get-LatestReleaseTag -Repository $Repo
if ($latestTag) {
    Write-Host "  Downloading Siphonix $latestTag..." -ForegroundColor Cyan
    $asset = "siphonix-$latestTag-windows-x86_64.zip"
    $url = "https://github.com/$Repo/releases/download/$latestTag/$asset"
    $tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("siphonix-setup-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
    try {
        $zipPath = Join-Path $tmpDir $asset
        Invoke-WebRequest -Uri $url -OutFile $zipPath -UseBasicParsing -TimeoutSec 60
        Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force
        $extracted = Get-ChildItem -Path $tmpDir -Filter "siphonix.exe" -Recurse | Select-Object -First 1
        if ($extracted) {
            Copy-Item -Path $extracted.FullName -Destination $BinPath -Force
            Set-Content -Path $VersionFile -Value $latestTag -NoNewline
            Write-Host "  [OK] Installed Siphonix $latestTag to $BinPath" -ForegroundColor Green
        } else {
            Write-Host "  Warning: siphonix.exe not found inside $asset." -ForegroundColor Yellow
        }
    } finally {
        Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
} else {
    Write-Host "  Warning: Could not check latest release right now; Siphonix will download on first launch." -ForegroundColor Yellow
}

# 6. Add install directory to User PATH
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$InstallDir*") {
    [Environment]::SetEnvironmentVariable("Path", "$userPath;$InstallDir", "User")
    Write-Host "  [OK] Added $InstallDir to User PATH" -ForegroundColor Green
}

# 7. Create Desktop & Start Menu shortcuts (searchable in Windows Search, clickable like an app)
$wshell = New-Object -ComObject WScript.Shell
$shortcutTargets = @(
    (Join-Path ([Environment]::GetFolderPath("Desktop")) "Siphonix.lnk"),
    (Join-Path ([Environment]::GetFolderPath("Programs")) "Siphonix.lnk")
)

foreach ($lnkPath in $shortcutTargets) {
    $shortcut = $wshell.CreateShortcut($lnkPath)
    $shortcut.TargetPath = "powershell.exe"
    $shortcut.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$LauncherPath`""
    $shortcut.WorkingDirectory = "$env:USERPROFILE"
    $shortcut.Description = "Siphonix — Universal Media Downloader"
    if (Test-Path $IconPath) {
        $shortcut.IconLocation = $IconPath
    }
    $shortcut.Save()
    Write-Host "  [OK] Created shortcut: $lnkPath" -ForegroundColor Green
}

Write-Host ""
Write-Host "  All done! You can now:" -ForegroundColor Green
Write-Host "    • Double-click 'Siphonix' on the Desktop, OR" -ForegroundColor White
Write-Host "    • Press the Windows key, type 'Siphonix', and press Enter!" -ForegroundColor White
Write-Host "    • Future updates download automatically every time he opens it." -ForegroundColor Cyan
Write-Host ""
