# Install Benedict on Windows without WSL, Docker or administrator rights.
#
#   irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1))) -Start example
#
# It downloads the release zip and its SHA256SUMS, checks the hash, puts benedict.exe and courier.exe in
# PREFIX\bin (default %LOCALAPPDATA%\benedict), adds that folder to the user's PATH, sets LIBRARY_CONFIG, LIBRARY_DB and
# LIBRARY_ROOM_SOCKET for the user, and creates the library (empty, or the bundled example with -Start example).
# -Autostart also starts the room service at sign-in (HKCU Run). -Uninstall removes what the installer added
# and keeps the library folder. Settings can also come from BENEDICT_VERSION, BENEDICT_PREFIX, BENEDICT_NAME,
# BENEDICT_LIBRARY, BENEDICT_START, BENEDICT_ARCHIVE, BENEDICT_SHARED=1 and BENEDICT_AUTOSTART=1, so
# "irm ... | iex" works without arguments.
#
# More than one library: run it again with -Name NAME. Each library gets its own folder, registry, database, room
# and sign-in entry (BenedictRoom-NAME); its settings go to PREFIX\NAME.env.ps1 instead of the user's environment.
# -Shared sets a library up for several people or agents: its room runs at low integrity in a job object and writes
# only its own folder, and the account's other libraries are not readable from it. The account's libraries are
# listed in %LOCALAPPDATA%\benedict\libraries.
param(
    [string]$Version = $env:BENEDICT_VERSION,
    [string]$Prefix = $env:BENEDICT_PREFIX,
    [string]$Name = $env:BENEDICT_NAME,
    [string]$Library = $env:BENEDICT_LIBRARY,
    [ValidateSet('', 'empty', 'example')][string]$Start = $env:BENEDICT_START,
    # A release zip already on this PC; its SHA256SUMS must sit beside it unless -Sha256 is given.
    [string]$Archive = $env:BENEDICT_ARCHIVE,
    [string]$Sha256 = '',
    [switch]$Shared,
    [switch]$Autostart,
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$Repo = 'benedict-library/benedict'
$Target = 'x86_64-pc-windows-gnu'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (-not $Prefix) { $Prefix = Join-Path $env:LOCALAPPDATA 'benedict' }
# A library folder given without a name is named after the folder, so two folders never share settings.
if (-not $Name) { if ($Library) { $Name = (Split-Path $Library -Leaf) -replace '[^A-Za-z0-9_.-]', '-' } else { $Name = 'library' } }
if ($Name -notmatch '^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$') { throw "-Name is letters, digits, '-', '_' or '.'" }
$LibraryGiven = [bool]$Library
if (-not $Library) { $Library = Join-Path $Prefix $Name }
$Library = [IO.Path]::GetFullPath($Library)
if (-not $Start) { $Start = 'empty' }
$Bin = Join-Path $Prefix 'bin'
if ($env:BENEDICT_AUTOSTART -eq '1') { $Autostart = $true }
if ($env:BENEDICT_SHARED -eq '1') { $Shared = $true }
# The first library keeps the plain names; every other library carries its name.
$Default = $Name -eq 'library'
$RunName = if ($Default) { 'BenedictRoom' } else { "BenedictRoom-$Name" }
$EnvScript = Join-Path $Prefix "$Name.env.ps1"
$ListDir = Join-Path $env:LOCALAPPDATA 'benedict'
$List = Join-Path $ListDir 'libraries'

function Say($text) { Write-Host "benedict: $text" }

function Read-List { if (Test-Path $List) { @(Get-Content $List | Where-Object { $_ }) } else { @() } }

# The user's Path is read and written unexpanded, so entries such as %USERPROFILE%\bin stay as they were.
# Setting LIBRARY_CONFIG afterwards tells open programs that the environment changed.
function Set-UserPath([bool]$add) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $raw = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $parts = @(($raw -split ';') | Where-Object { $_ -and $_ -ne $Bin })
        if ($add) { $parts += $Bin }
        $value = $parts -join ';'
        if ($value -ne $raw) { $key.SetValue('Path', $value, [Microsoft.Win32.RegistryValueKind]::ExpandString) }
    } finally {
        $key.Close()
    }
}

if ($Uninstall) {
    # Given only a name, the library's folder is the one its settings name.
    if (-not $LibraryGiven -and (Test-Path $EnvScript)) {
        $named = Get-Content $EnvScript | Where-Object { $_ -like '$env:LIBRARY_CONFIG = *' } | Select-Object -First 1
        if ($named) { $Library = Split-Path ((($named -split " = '", 2)[1] -replace "'$", '') -replace "''", "'") -Parent }
    }
    Remove-ItemProperty -Path $RunKey -Name $RunName -ErrorAction SilentlyContinue
    Remove-Item -Force $EnvScript -ErrorAction SilentlyContinue
    $rest = @(Read-List | Where-Object { $_ -ne $Library })
    if ($rest.Count -gt 0) { Set-Content -Path $List -Value $rest } else { Remove-Item -Force $List -ErrorAction SilentlyContinue }
    $current = [Environment]::GetEnvironmentVariable('LIBRARY_CONFIG', 'User')
    if ($current -and $current.StartsWith($Library)) {
        foreach ($var in 'LIBRARY_CONFIG', 'LIBRARY_DB', 'LIBRARY_ROOM_SOCKET', 'LIBRARY_SHARED') { [Environment]::SetEnvironmentVariable($var, $null, 'User') }
    }
    if ($rest.Count -gt 0) {
        Say "removed the settings of the library in $Library and kept the library; the programs stay for the other libraries"
        return
    }
    Get-Process benedict -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin*" } | Stop-Process -Force
    Set-UserPath $false
    if (Test-Path $Bin) { Remove-Item -Recurse -Force $Bin }
    Say "removed $Bin, its PATH entry and settings; the library in $Library is kept"
    return
}

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$work = Join-Path ([IO.Path]::GetTempPath()) ('benedict-install-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    if ($Archive) {
        $zip = (Resolve-Path $Archive).Path
        $sums = Join-Path (Split-Path $zip) 'SHA256SUMS'
    } else {
        if (-not $Version) {
            $Version = ((Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest").tag_name) -replace '^v', ''
        }
        $base = "https://github.com/$Repo/releases/download/v$Version"
        $zip = Join-Path $work "benedict-$Version-$Target.zip"
        $sums = Join-Path $work 'SHA256SUMS'
        Say "downloading Benedict $Version"
        Invoke-WebRequest -UseBasicParsing "$base/benedict-$Version-$Target.zip" -OutFile $zip
        Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile $sums
    }
    $zipName = Split-Path $zip -Leaf
    if (-not $Sha256) {
        if (-not (Test-Path $sums)) { throw "no SHA256SUMS beside $zip; pass -Sha256" }
        $line = Get-Content $sums | Where-Object { ($_ -split '\s+')[1] -eq $zipName } | Select-Object -First 1
        if (-not $line) { throw "SHA256SUMS has no line for $zipName" }
        $Sha256 = ($line -split '\s+')[0]
    }
    $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    if ($actual -ne $Sha256.ToLower()) { throw ('SHA-256 mismatch for ' + $zipName + ': expected ' + $Sha256 + ', got ' + $actual) }
    Say "SHA-256 checked ($actual)"

    Expand-Archive -Path $zip -DestinationPath $work -Force
    $unpacked = Get-ChildItem -Path $work -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'benedict.exe') } | Select-Object -First 1
    if (-not $unpacked) { throw "$zipName holds no benedict.exe" }
    New-Item -ItemType Directory -Force -Path $Bin | Out-Null
    foreach ($file in 'benedict.exe', 'courier.exe', 'LICENSE', 'README.md', 'THIRD_PARTY.md') {
        $from = Join-Path $unpacked.FullName $file
        $to = Join-Path $Bin $file
        if (-not (Test-Path $from)) { continue }
        # A program in use cannot be overwritten but can be renamed; the old copy goes at the next install.
        if ($file -like '*.exe' -and (Test-Path $to)) {
            Remove-Item -Force "$to.old" -ErrorAction SilentlyContinue
            Move-Item -Force $to "$to.old"
        }
        Copy-Item -Force $from $to
    }
    Set-UserPath $true
    if (($env:Path -split ';') -notcontains $Bin) { $env:Path = $env:Path + ';' + $Bin }

    $config = Join-Path $Library 'library.json'
    $socket = Join-Path $Library 'rooms.sock'
    $benedict = Join-Path $Bin 'benedict.exe'
    New-Item -ItemType Directory -Force -Path $Library | Out-Null
    New-Item -ItemType Directory -Force -Path $ListDir | Out-Null
    if ((Read-List) -notcontains $Library) { Add-Content -Path $List -Value $Library }

    # A shared library runs only inside the sandbox: check it works here before anything else is set up.
    if ($Shared) {
        $env:LIBRARY_CONFIG = $config
        $env:LIBRARY_SHARED = '1'
        & $benedict sandbox -- $benedict --version | Out-Null
        $ok = $LASTEXITCODE -eq 0
        Remove-Item Env:LIBRARY_SHARED -ErrorAction SilentlyContinue
        if (-not $ok) { throw "the shared library in $Library needs the sandbox named above; nothing else was set up" }
    }

    $database = Join-Path $Library 'library.sqlite3'
    $settings = @(@('LIBRARY_CONFIG', $config), @('LIBRARY_DB', $database), @('LIBRARY_ROOM_SOCKET', $socket))
    if ($Shared) { $settings += ,@('LIBRARY_SHARED', '1') }
    foreach ($pair in $settings) { Set-Item -Path ('env:' + $pair[0]) -Value $pair[1] }
    if (-not $Shared) { Remove-Item Env:LIBRARY_SHARED -ErrorAction SilentlyContinue }
    if ($Default) {
        foreach ($pair in $settings) { [Environment]::SetEnvironmentVariable($pair[0], $pair[1], 'User') }
        if (-not $Shared) { [Environment]::SetEnvironmentVariable('LIBRARY_SHARED', $null, 'User') }
    }
    $lines = @($settings | ForEach-Object { '$env:' + $_[0] + " = '" + ($_[1] -replace "'", "''") + "'" })
    if (-not $Shared) { $lines += 'Remove-Item Env:LIBRARY_SHARED -ErrorAction SilentlyContinue' }
    Set-Content -Path $EnvScript -Value $lines

    $installed = (& $benedict --version | ConvertFrom-Json).version
    if (Test-Path $config) {
        Say "keeping the library in $Library"
    } else {
        $initArgs = @('init')
        if ($Start -eq 'example') { $initArgs += '--demo' }
        & $benedict @initArgs | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "benedict init failed in $Library" }
        Say "created the $Start library in $Library"
    }
    if ($Autostart) {
        $quoted = $benedict -replace "'", "''"
        $inline = ($lines | Where-Object { $_ -like '$env:*' }) -join '; '
        $command = 'powershell.exe -NoProfile -WindowStyle Hidden -Command "' + $inline + "; & '" + $quoted + "' room serve" + '"'
        Set-ItemProperty -Path $RunKey -Name $RunName -Value $command
        Say "the room service ($Name) starts at sign-in"
    }
    Say "Benedict $installed is ready in $Bin"
    if (-not $Default) { Say "use this library in a PowerShell window with:  . '$EnvScript'" }
    if ($Shared) { Say 'a shared library: its room runs in the sandbox; give each caller a pass with: benedict gate pass add NAME' }
    Say 'start the room in another window:  benedict room serve'
    Say 'then search and read:              benedict search WORDS  /  benedict read PAGE.md'
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
