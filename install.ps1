# Installs (or updates) Splitwire for Windows. In PowerShell:
#
#   irm https://raw.githubusercontent.com/arpanz/Splitwire/main/install.ps1 | iex
#
# Downloads the latest release to %LOCALAPPDATA%\Programs\Splitwire, adds Splitwire to the
# Start menu and starts it. No admin rights needed. Files downloaded this way aren't marked
# as coming from the internet, so SmartScreen doesn't stop the app.
#
# If Cloudflare WARP isn't installed, offers to download its installer (an .msi signed by
# Cloudflare) and start it. That installer asks Windows for admin permission; Splitwire itself
# never does. WARP's terms are accepted by the user in WARP's own app.
#
# For testing: $env:SPLITWIRE_ZIP = <path or URL> uses that zip, $env:SPLITWIRE_DIR = <folder>
# installs there, $env:SPLITWIRE_NO_OPEN = 1 neither starts it nor adds the shortcut (nor
# offers WARP), $env:SPLITWIRE_NO_WARP = 1 doesn't offer WARP. Nor does a run without a
# console to answer in, or in CI.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'  # Invoke-WebRequest is far slower with the progress bar

$zip = if ($env:SPLITWIRE_ZIP) { $env:SPLITWIRE_ZIP } else { 'https://github.com/arpanz/Splitwire/releases/latest/download/Splitwire-windows-x64.zip' }
$dir = if ($env:SPLITWIRE_DIR) { $env:SPLITWIRE_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\Splitwire' }
$exe = Join-Path $dir 'Splitwire.exe'

function Say($text) { Write-Host $text -ForegroundColor Cyan }

# Cloudflare WARP's command line, there once WARP is installed.
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }  # 64-bit, even from 32-bit PowerShell
$warp = Join-Path $programFiles 'Cloudflare\Cloudflare WARP\warp-cli.exe'

# A failed download says what to do instead of showing PowerShell's error, and sets $failed:
# the script then stops after the cleanup in finally.
$failed = $false
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("splitwire-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Say 'Downloading Splitwire. There is no progress bar; this can take a minute...'
    $file = Join-Path $tmp 'Splitwire.zip'
    try {
        if (Test-Path -LiteralPath $zip) { Copy-Item -LiteralPath $zip $file } else { Invoke-WebRequest -UseBasicParsing -Uri $zip -OutFile $file }
        # A sign-in or block page also downloads fine, and fails here.
        Expand-Archive -LiteralPath $file -DestinationPath (Join-Path $tmp 'x')
    }
    catch {
        Write-Host "Couldn't download Splitwire. This network may block GitHub, or sent a sign-in page." -ForegroundColor Yellow
        Write-Host '  1. If this Wi-Fi has a sign-in page, sign in in your browser first.'
        Write-Host '  2. Or connect this PC to your phone''s hotspot.'
        Write-Host 'Then run the same command again.'
        Write-Host "Details: $($_.Exception.Message)" -ForegroundColor DarkGray
        $failed = $true
    }
    if (-not $failed -and -not (Test-Path (Join-Path $tmp 'x\Splitwire.exe'))) {
        Write-Host 'Splitwire.exe is missing from the download. Your antivirus may have removed it.' -ForegroundColor Yellow
        Write-Host 'If you trust it: Windows Security > Virus & threat protection > Protection history > the item > Actions > Allow.'
        Write-Host 'Then run the same command again.'
        $failed = $true
    }
    if (-not $failed) {
        # Quit the copy being replaced; quitting restores the proxy settings it changed.
        $running = Get-Process -Name Splitwire -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
        if ($running) {
            Say 'Closing the old Splitwire...'
            Start-Process -FilePath $exe -ArgumentList '--quit' -Wait
            $running | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
            $running | Where-Object { -not $_.HasExited } | Stop-Process -Force
            Start-Sleep -Milliseconds 500
        }

        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Copy-Item -Path (Join-Path $tmp 'x\*') -Destination $dir -Recurse -Force
        Get-ChildItem -LiteralPath $dir -Recurse -File | Unblock-File
        Say "Installed to $dir"

        if (-not $env:SPLITWIRE_NO_OPEN) {
            $programs = [Environment]::GetFolderPath('Programs')
            $shell = New-Object -ComObject WScript.Shell
            $link = $shell.CreateShortcut((Join-Path $programs 'Splitwire.lnk'))
            $link.TargetPath = $exe
            $link.WorkingDirectory = $dir
            $link.Description = 'Gets Cloudflare WARP working on networks that block it'
            $link.Save()
            Start-Process -FilePath $exe
            Say 'Splitwire is running. Click the shield next to the clock (click ^ first if you don''t see it).'
            Write-Host 'To open it later, press the Windows key and type Splitwire.'
            if (Test-Path $warp) {
                Write-Host 'Turn the WARP switch on and wait until it says "WARP is on". On a network that blocks WARP, this can take up to 5 minutes.'
            }
        }
    }
}
finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
# Under `irm | iex` an exit would close the PowerShell window before the message can be read.
if ($failed) { if ($PSCommandPath) { exit 1 } else { return } }

# Cloudflare WARP. Nothing here fails the install: the bypass works without WARP.
if (-not (Test-Path $warp)) {
    Write-Host ''
    $ask = -not ($env:SPLITWIRE_NO_WARP -or $env:SPLITWIRE_NO_OPEN -or $env:CI) -and
        [Environment]::UserInteractive -and -not [Console]::IsInputRedirected
    $answer = 'n'
    if ($ask) {
        Write-Host "Splitwire's main switch needs Cloudflare WARP, a free app from Cloudflare. It isn't on this PC yet."
        Write-Host 'Download it now? About 70 MB. (Without it, only the bypass for websites works.)'
        # Some hosts look interactive but can't read input: then treat it as a no.
        $answer = try { Read-Host 'Press Enter for yes, or type n and press Enter to skip' } catch { 'n' }
    }
    if ($answer -match '^\s*n') {
        Write-Host "Splitwire's WARP switch needs Cloudflare WARP, a free app from Cloudflare."
        Write-Host "To get it later: click Splitwire's shield, then Get Cloudflare WARP."
        Write-Host "If the download or WARP's setup doesn't work on this network, do it once on your phone's hotspot."
    }
    else {
        $blockPage = 'This network sent a sign-in or block page instead of WARP.'
        try {
            $downloads = try { (New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path } catch { $null }
            if (-not $downloads) { $downloads = Join-Path $env:USERPROFILE 'Downloads' }
            New-Item -ItemType Directory -Force -Path $downloads | Out-Null
            $msi = Join-Path $downloads 'Cloudflare_WARP.msi'
            Say 'Downloading Cloudflare WARP (about 70 MB). There is no progress bar; this can take a few minutes...'
            Invoke-WebRequest -UseBasicParsing -Uri 'https://downloads.cloudflareclient.com/v1/download/windows/ga' -OutFile $msi
            # A network's block page or captive portal also downloads fine: only start what Cloudflare
            # signed. (Checked under its .msi name: Windows picks the signature format partly by extension.)
            $sig = Get-AuthenticodeSignature -LiteralPath $msi
            if ($sig.Status -ne 'Valid' -or -not $sig.SignerCertificate -or $sig.SignerCertificate.GetNameInfo('SimpleName', $false) -ne 'Cloudflare, Inc.') {
                Remove-Item -LiteralPath $msi -Force -ErrorAction SilentlyContinue
                throw $blockPage
            }
            Start-Process -FilePath 'msiexec.exe' -ArgumentList '/i', "`"$msi`""
            Say "Cloudflare's installer is starting. Next:"
            Write-Host '  1. Windows asks "Do you want to allow this app to make changes to your device?". Click Yes and finish the installer.'
            Write-Host '  2. Open the Cloudflare WARP app (Start menu, or the cloud icon next to the clock) and accept its terms.'
            Write-Host '  3. Click Splitwire''s shield and turn WARP on. Wait until it says "WARP is on" or "Done. WARP is set up."'
            Write-Host "If step 2 or 3 doesn't work on this network, do them once on your phone's hotspot."
            Write-Host "Then go back to your usual Wi-Fi. WARP turns on by itself in a minute or two."
        }
        catch {
            $blocked = $_.Exception.Message -eq $blockPage
            if ($blocked) { Write-Host $blockPage -ForegroundColor Yellow }
            else { Write-Host "Couldn't download Cloudflare WARP. This network probably blocks Cloudflare." -ForegroundColor Yellow }
            Write-Host "  1. Connect this PC to your phone's hotspot."
            Write-Host "  2. Click Splitwire's shield, then Get Cloudflare WARP."
            Write-Host '  3. Stay on the hotspot until WARP is installed, its terms are accepted, and Splitwire says "WARP is on" or "Done. WARP is set up."'
            Write-Host '  4. Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two.'
            if (-not $blocked) { Write-Host "Details: $($_.Exception.Message)" -ForegroundColor DarkGray }
        }
    }
}

# The picture guide comes in the zip; Splitwire's Help button opens it too.
if (Test-Path -LiteralPath (Join-Path $dir 'Start here.png')) {
    Write-Host ''
    Write-Host "Help with pictures: $dir\Start here.png (or click Help in Splitwire)."
}
