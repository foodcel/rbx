# Installs rbx, or brings it up to date:  irm https://raw.githubusercontent.com/foodcel/rbx/main/install.ps1 | iex
# No admin rights, no questions. To take it away: delete rbx.exe in %LOCALAPPDATA%\live, and the folder's line in your PATH. The rest of the folder is yours: logins, settings, key.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # Windows PowerShell downloads many times slower with the bar
    $name = 'rbx'
    $to = Join-Path $env:LOCALAPPDATA 'live'
    $temp = Join-Path ([IO.Path]::GetTempPath()) "$name-$PID"
    New-Item -ItemType Directory -Force $to, $temp | Out-Null
    try {
        $release = Invoke-RestMethod "https://api.github.com/repos/foodcel/$name/releases/latest"
        $asset = $release.assets | Where-Object name -like '*-windows-x86_64.zip' | Select-Object -First 1
        if (-not $asset) { throw "$($release.tag_name) of $name has no file for Windows yet. Try again in some minutes" }
        $zip = Join-Path $temp 'it.zip'
        Invoke-WebRequest $asset.browser_download_url -OutFile $zip -UseBasicParsing
        if ($asset.digest -ne 'sha256:' + (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()) { throw "the download of $name is damaged. Try again" }
        Expand-Archive $zip $temp -Force
        $exe = Join-Path $to "$name.exe"
        # The guard belongs to the version that runs: it ends by that one's hand. Never while a test player is up
        $guard = $browser = $false
        if (Test-Path $exe) {
            $now = { & $exe guard --json | Out-String }
            if ((& $now) -notmatch '"players":\[\]') { throw 'a test player is up: nothing is installed. Try again when no agent plays' }
            $guard = Test-Path (Join-Path $to 'guard')
            & $exe guard off | Out-Null
            for ($i = 0; $i -lt 40 -and (& $now) -notmatch '"state":"off"'; $i++) { Start-Sleep 1 }
            if ((& $now) -notmatch '"state":"off"') {
                if ($guard) { & $exe guard on | Out-Null }
                throw 'rbx is still at work. Is your own Roblox open? Close it and try again'
            }
        }
        # A program that runs can not be overwritten, only renamed
        Get-ChildItem $to -Filter "$name.old-*" | Remove-Item -Force -ErrorAction SilentlyContinue
        $old = "$name.old-$([DateTime]::Now.Ticks).exe"
        try {
            if (Test-Path $exe) { Rename-Item $exe $old }
            Move-Item (Join-Path $temp "$name.exe") $exe
        } catch {
            if (Test-Path (Join-Path $to $old)) { Rename-Item (Join-Path $to $old) "$name.exe" }
            throw
        } finally { if ($guard -and (Test-Path $exe)) { & $exe guard on | Out-Null } }
        # Through the registry: the short way would write out every %NAME% in your PATH
        $key = Get-Item 'HKCU:\Environment'
        $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($key.GetValueNames() -contains 'Path') { $key.GetValueKind('Path') } else { 'ExpandString' }
        if (($path -split ';') -notcontains $to) {
            Set-ItemProperty 'HKCU:\Environment' Path ((@($path.TrimEnd(';'), $to) | Where-Object { $_ }) -join ';') -Type $kind
            [Environment]::SetEnvironmentVariable('foodcel_path', $null, 'User') # tells the programs that are open
        }
        if (($env:Path -split ';') -notcontains $to) { $env:Path += ";$to" }
        Write-Host "$name $($release.tag_name) is installed: $exe"
        $first = (Get-Command $name -ErrorAction SilentlyContinue).Source
        if ($first -and $first -ne $exe) { Write-Host "Careful: another $name comes first on your PATH: $first" }
        if (-not (Test-Path "$env:LOCALAPPDATA\ms-playwright\chromium-*\chrome-win64\chrome.exe")) {
            if (Get-Command npx -ErrorAction SilentlyContinue) { npx -y playwright install chromium; $browser = $LASTEXITCODE -eq 0 }
            if (-not $browser) { Write-Host 'Missing: the browser in which test accounts sign in. Install Node, then: npx playwright install chromium' }
        }
        if (-not (Test-Path "$env:LOCALAPPDATA\Roblox\Versions\*\RobloxPlayerBeta.exe")) { Write-Host 'Missing: the Roblox app. Install it from https://www.roblox.com/download and open it once' }
        Write-Host "Next, both by the owner: 'rbx login' signs a test account in, and the Open Cloud key goes into $(Join-Path $to 'key')"
    } finally { Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue }
}
