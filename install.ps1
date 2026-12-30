# LONTAR CLI Universal Interactive Installer for Windows (PowerShell 5.1 & 7+)
# Compatible with both `irm https://crootagent.github.io/install.ps1 | iex` and `.\install.ps1`

$ErrorActionPreference = "Stop"

# Ensure TLS 1.2 for GitHub Releases on Windows PowerShell 5.1
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {}

# Parse optional arguments or environment variables (safe for `irm ... | iex`)
$Yes = ($env:LONTAR_YES -eq "1" -or $env:LONTAR_YES -eq "true")
$InstallDir = if ($env:LONTAR_INSTALL_DIR) { $env:LONTAR_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".local\bin" }
$Lang = if ($env:LONTAR_LANG) { $env:LONTAR_LANG } else { "" }

for ($i = 0; $i -lt $args.Count; $i++) {
    switch -Regex ($args[$i]) {
        '^(-y|--yes|-Yes)$' { $Yes = $true }
        '^(--dir|-InstallDir)$' {
            if ($i + 1 -lt $args.Count) { $InstallDir = $args[++$i] }
        }
        '^(--lang|-Lang)$' {
            if ($i + 1 -lt $args.Count) { $Lang = $args[++$i] }
        }
    }
}

$Repo = "CRootAgent/crootagent"
$BinaryPath = Join-Path $InstallDir "lontar.exe"

# 1. Show Logo and Menu (ASCII-safe so Windows PowerShell 5.1 `irm | iex` never shows mojibake)
Write-Host ""
Write-Host "  LONTAR CLI Installer (Windows)" -ForegroundColor Cyan
Write-Host "  There are many agent harnesses but this one is yours" -ForegroundColor DarkGray
Write-Host ""
Write-Host "Installation:" -ForegroundColor White
Write-Host "  Lontar will install to $BinaryPath" -ForegroundColor Gray
Write-Host ""
Write-Host "Choose an action:" -ForegroundColor White
Write-Host "  y    Install Lontar (default)" -ForegroundColor Green
Write-Host "  n    Do nothing" -ForegroundColor DarkGray
Write-Host ""

# 2. Choice Handling
$choice = "y"
if (-not $Yes) {
    try {
        if ([Console]::IsInputRedirected) {
            $choice = "y"
        } else {
            Write-Host -NoNewline "  Press [y/n] (Enter = y): " -ForegroundColor White
            $key = [Console]::ReadKey($true)
            Write-Host $key.KeyChar
            if ($key.KeyChar -eq 'n' -or $key.KeyChar -eq 'N' -or $key.KeyChar -eq 'q' -or $key.KeyChar -eq 'Q') {
                $choice = "n"
            } else {
                $choice = "y"
            }
        }
    } catch {
        $choice = "y"
    }
}

if ($choice -eq "n") {
    Write-Host "Installation cancelled." -ForegroundColor DarkGray
    return
}

Write-Host "Will install Lontar." -ForegroundColor Green
Write-Host ""

if ([string]::IsNullOrWhiteSpace($Lang)) {
    $Lang = "id"
    if (-not $Yes -and -not [Console]::IsInputRedirected) {
        Write-Host "Choose interface & AI language (changeable anytime via /language):" -ForegroundColor White
        Write-Host "   1. Bahasa Indonesia [id] (default)    7. Portuguese [pt]" -ForegroundColor Gray
        Write-Host "   2. English [en]                       8. Russian [ru]" -ForegroundColor Gray
        Write-Host "   3. Chinese [zh]                       9. Japanese [ja]" -ForegroundColor Gray
        Write-Host "   4. Spanish [es]                      10. French [fr]" -ForegroundColor Gray
        Write-Host "   5. Hindi [hi]                        11. German [de]" -ForegroundColor Gray
        Write-Host "   6. Arabic [ar]                       12. Korean [ko]" -ForegroundColor Gray
        $langInput = (Read-Host "  Select [1-12 or code, Enter = 1]").Trim().ToLower()
        $langMap = @{
            "" = "id"; "1" = "id"; "id" = "id";
            "2" = "en"; "en" = "en";
            "3" = "zh"; "zh" = "zh";
            "4" = "es"; "es" = "es";
            "5" = "hi"; "hi" = "hi";
            "6" = "ar"; "ar" = "ar";
            "7" = "pt"; "pt" = "pt";
            "8" = "ru"; "ru" = "ru";
            "9" = "ja"; "ja" = "ja";
            "10" = "fr"; "fr" = "fr";
            "11" = "de"; "de" = "de";
            "12" = "ko"; "ko" = "ko"
        }
        if ($langMap.ContainsKey($langInput)) {
            $Lang = $langMap[$langInput]
        }
        Write-Host "  [OK] Language set to $Lang." -ForegroundColor Green
        Write-Host ""
    }
}

# 3. Create target & temporary directories
if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

$TempDir = Join-Path $env:TEMP ("lontar_install_" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

function Show-Step($pct, $msg) {
    $filled = [math]::Floor($pct / 5)
    $empty = 20 - $filled
    $bar = ("#" * $filled) + ("-" * $empty)
    Write-Host ("  [{0}] {1,3}%  {2}" -f $bar, $pct, $msg) -ForegroundColor Cyan
}

$prevProgress = $ProgressPreference
try {
    Show-Step 20 "Preparing installation environment..."
    $installed = $false

    if (Test-Path "crootagent\target\release\lontar.exe") {
        Show-Step 60 "Installing from local release build..."
        Copy-Item -Path "crootagent\target\release\lontar.exe" -Destination $BinaryPath -Force
        $installed = $true
    } elseif (Test-Path "target\release\lontar.exe") {
        Show-Step 60 "Installing from local release build..."
        Copy-Item -Path "target\release\lontar.exe" -Destination $BinaryPath -Force
        $installed = $true
    } else {
        $AssetUrl = "https://github.com/$Repo/releases/latest/download/lontar-windows-x86_64.zip"
        $ZipPath = Join-Path $TempDir "lontar.zip"

        Show-Step 50 "Downloading latest Windows release from GitHub ($Repo)..."
        try {
            $ProgressPreference = 'SilentlyContinue'
            Invoke-WebRequest -Uri $AssetUrl -OutFile $ZipPath -UseBasicParsing
            Show-Step 75 "Extracting lontar.exe..."
            Expand-Archive -Path $ZipPath -DestinationPath $TempDir -Force
            $exeFile = Get-ChildItem -Path $TempDir -Filter "lontar.exe" -Recurse | Select-Object -First 1
            if ($null -eq $exeFile) {
                throw "lontar.exe not found inside downloaded archive."
            }
            try {
                Copy-Item -Path $exeFile.FullName -Destination $BinaryPath -Force
            } catch {
                throw "Cannot overwrite $BinaryPath (close any running 'lontar' terminal first): $($_.Exception.Message)"
            }
            $installed = $true
        } catch {
            Write-Host "  [WARN] GitHub install step failed: $($_.Exception.Message)" -ForegroundColor Yellow
            if (Get-Command cargo -ErrorAction SilentlyContinue) {
                Show-Step 75 "Falling back to Cargo source build..."
                if (Test-Path "crootagent\Cargo.toml") {
                    Push-Location "crootagent"
                    try {
                        cargo build --release -q
                        Copy-Item -Path "target\release\lontar.exe" -Destination $BinaryPath -Force
                        $installed = $true
                    } finally { Pop-Location }
                } elseif (Test-Path "Cargo.toml") {
                    cargo build --release -q
                    Copy-Item -Path "target\release\lontar.exe" -Destination $BinaryPath -Force
                    $installed = $true
                }
            }
        }
    }

    if (-not $installed -or -not (Test-Path $BinaryPath)) {
        throw "Failed to install Lontar CLI. Check your internet connection or download manually from https://github.com/$Repo/releases/latest"
    }

    Show-Step 90 "Configuring language ($Lang) & User PATH..."
    try { & $BinaryPath config language $Lang 2>&1 | Out-Null } catch {}

    # Add to User PATH if missing (case-insensitive)
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $pathParts = @()
    if (-not [string]::IsNullOrWhiteSpace($UserPath)) {
        $pathParts = $UserPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    }
    if (-not ($pathParts | Where-Object { $_.TrimEnd('\') -ieq $InstallDir.TrimEnd('\') })) {
        $newUserPath = if ($pathParts.Count -gt 0) { ($pathParts + $InstallDir) -join ';' } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $newUserPath, "User")
    }
    if (-not (($env:Path -split ';') | Where-Object { $_.TrimEnd('\') -ieq $InstallDir.TrimEnd('\') })) {
        $env:Path = "$env:Path;$InstallDir"
    }

    Show-Step 100 "Installation complete!"
    Write-Host ""
    Write-Host "  [OK] Installed Lontar CLI successfully to $BinaryPath (lang: $Lang)" -ForegroundColor Green
    Write-Host "  Run 'lontar' (or open a new terminal) to launch Lontar CLI." -ForegroundColor Gray
    Write-Host ""
} finally {
    $ProgressPreference = $prevProgress
    Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue
}
