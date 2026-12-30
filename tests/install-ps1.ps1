# The one-line installer on Windows, there and back: install from an archive, use the library, remove it.
#   powershell -NoProfile -ExecutionPolicy Bypass -File tests\install-ps1.ps1 -Archive PATH\benedict-X.Y.Z-x86_64-pc-windows-gnu.zip
# SHA256SUMS sits beside the archive. Everything goes under a temporary folder; the user's Path is compared before and
# after, and nothing is registered to start at sign-in.
param([Parameter(Mandatory = $true)][string]$Archive)
$ErrorActionPreference = 'Stop'
$installer = Join-Path (Split-Path $PSScriptRoot) 'install.ps1'
$work = Join-Path ([IO.Path]::GetTempPath()) ('benedict-check-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$prefix = Join-Path $work 'programs'
$docs = Join-Path $work 'my project'
New-Item -ItemType Directory -Force -Path $docs | Out-Null
[IO.File]::WriteAllText((Join-Path $docs 'payments.md'), "# Payments`n`nWe retry a failed card charge three times.`n")
function Fail($text) { throw "FAIL install.ps1: $text" }
function UserPath { [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Install([string[]]$more) {
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $installer -Archive $Archive -Prefix $prefix -Semantic off -NoAutostart @more | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail "the installer ended with $LASTEXITCODE" }
}
# What a room started from this settings script sees of a name, in a process of its own.
function Seen($script, $name) {
    $line = "iex (gc -Raw '" + ($script -replace "'", "''") + "'); [Environment]::GetEnvironmentVariable('$name')"
    "$(& powershell.exe -NoProfile -Command $line)"
}
# The list of the account's libraries and the embedding server's folder are the account's: the check gets its own.
$account = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $work 'account'
New-Item -ItemType Directory -Force -Path $env:LOCALAPPDATA | Out-Null
$before = UserPath
$room = $null
try {
    Install @('-Name', 'check', '-Folder', $docs)
    $script = Join-Path $prefix 'check.env.ps1'
    $library = Join-Path $prefix 'check'
    if ((Seen $script 'LIBRARY_GATE_TIMEOUT') -ne '') { Fail 'a setting came from nowhere' }

    # Settings of the user's own: read after the installer's, kept by the next install.
    $own = Join-Path $library 'settings.env'
    $text = "# my settings`nLIBRARY_GATE_TIMEOUT=7`n`nLIBRARY_JUDGE_COMMAND=`"judge --as 'a b' x=1`"`nLIBRARY_CARE=0`nLIBRARY_NOTE=도서관`n"
    [IO.File]::WriteAllText($own, $text)
    foreach ($pair in @('LIBRARY_GATE_TIMEOUT', '7'), @('LIBRARY_JUDGE_COMMAND', "judge --as 'a b' x=1"), @('LIBRARY_CARE', '0')) {
        $got = Seen $script $pair[0]
        if ($got -ne $pair[1]) { Fail "$($pair[0]) is '$got' for the room, not '$($pair[1])' of settings.env" }
    }
    $length = & powershell.exe -NoProfile -Command ("iex (gc -Raw '" + ($script -replace "'", "''") + "'); `$env:LIBRARY_NOTE.Length")
    if ("$length" -ne '3') { Fail "a Korean value was read as $length letters, not 3" }
    # Text in the file is a value, never a command.
    $trap = Join-Path $work 'trap'
    [IO.File]::WriteAllText($own, $text + "LIBRARY_TRAP=`$(New-Item '$trap')`nNew-Item '$trap'`n")
    [void](Seen $script 'LIBRARY_TRAP')
    if (Test-Path $trap) { Fail 'a line of settings.env was run' }
    [IO.File]::WriteAllText($own, $text)
    Install @('-Name', 'check')
    if ([IO.File]::ReadAllText($own) -ne $text) { Fail 'the installer changed settings.env' }

    # The room itself starts with them, and the project's decision is found.
    $start = "iex (gc -Raw '" + ($script -replace "'", "''") + "'); & '" + ((Join-Path $prefix 'bin\benedict.exe') -replace "'", "''") + "' room serve"
    $room = Start-Process powershell.exe -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile', '-Command', $start
    . $script
    $b = Join-Path $prefix 'bin\benedict.exe'
    $ready = $false
    for ($i = 0; $i -lt 100 -and -not $ready; $i++) { $ErrorActionPreference = 'Continue'; & $b room ping *> $null; $ready = $LASTEXITCODE -eq 0; $ErrorActionPreference = 'Stop'; if (-not $ready) { Start-Sleep -Milliseconds 200 } }
    if (-not $ready) { Fail 'the room did not start' }
    $found = (& $b search 'retry card charge' | Out-String) | ConvertFrom-Json
    if ($found.hits[0].path -ne 'shelf:payments.md') { Fail "the search found $($found.hits[0].path)" }

    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $installer -Prefix $prefix -Name check -Uninstall | Out-Host
    if (Test-Path $script) { Fail 'the settings script is left' }
    if (Test-Path (Join-Path $prefix 'bin')) { Fail 'the programs are left' }
    if (-not (Test-Path $own)) { Fail 'the library folder is gone' }
    if ((UserPath) -ne $before) { Fail "the user's Path is not as it was" }
    Write-Host 'PASS install.ps1: install, settings of your own, room, search, install again, uninstall'
} finally {
    Get-Process benedict -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$prefix*" } | Stop-Process -Force
    if ($room -and -not $room.HasExited) { Stop-Process -Id $room.Id -Force -ErrorAction SilentlyContinue }
    # Also after a failure: the installer's Path entry goes, whatever else happened.
    if ((UserPath) -ne $before) { [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true).SetValue('Path', $before, 'ExpandString') }
    $env:LOCALAPPDATA = $account
    Start-Sleep -Milliseconds 500
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
