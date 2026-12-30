# Install Benedict on Windows without WSL, Docker or administrator rights.
#
#   irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1))) -Start example
#
# It downloads the release zip and its SHA256SUMS, checks the hash, puts benedict.exe and courier.exe in
# PREFIX\bin (default %LOCALAPPDATA%\benedict), adds that folder to the user's PATH, sets LIBRARY_CONFIG, LIBRARY_DB and
# LIBRARY_ROOM_SOCKET for the user, and creates the library (of the project you are in, of -Folder, empty, or the bundled
# example with -Start example). The room service starts now and at every sign-in (HKCU Run); -NoAutostart leaves it to
# you. -Version defaults to the release this installer belongs to ($Release below). -Uninstall removes what the
# installer added and keeps the library folder. Settings can also come from BENEDICT_VERSION, BENEDICT_PREFIX,
# BENEDICT_NAME, BENEDICT_LIBRARY, BENEDICT_START, BENEDICT_FOLDER, BENEDICT_SEMANTIC, BENEDICT_ARCHIVE, BENEDICT_SHARED=1
# and BENEDICT_AUTOSTART=0, so "irm ... | iex" works without arguments.
#
# Run it inside a git project and it asks whether that project's documents become the library, found from the first
# search on; -Folder names a folder without a question. The folder is only read.
#
# The room keeps the library itself: it follows what is written in the project, and starts the embedding server for
# search by meaning (llama.cpp and EmbeddingGemma 2, 340 MB, downloaded once, checked against the hashes below). It
# listens on this PC only. -Semantic off leaves it out; the search then goes by words.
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
    # The library's documents; default: the git project you are in, after you say yes.
    [string]$Folder = $env:BENEDICT_FOLDER,
    # Search by meaning too; default: on when the memory allows it and the library is not shared.
    [ValidateSet('', 'on', 'off')][string]$Semantic = $env:BENEDICT_SEMANTIC,
    # An embedding server of your own (a GPU, your model) instead of downloading one, and its model's name
    # (default: embeddinggemma-2).
    [string]$EmbedUrl = $env:BENEDICT_EMBED_URL,
    [string]$EmbedModel = $env:BENEDICT_EMBED_MODEL,
    # A release zip already on this PC; its SHA256SUMS must sit beside it unless -Sha256 is given.
    [string]$Archive = $env:BENEDICT_ARCHIVE,
    [string]$Sha256 = '',
    [switch]$Shared,
    [switch]$NoAutostart,
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$Repo = 'benedict-library/benedict'
# The release whose options this installer uses; it moves with the programs' version (core/tests/version.rs checks).
$Release = '0.7.0'
$Target = 'x86_64-pc-windows-gnu'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (-not $Prefix) { $Prefix = Join-Path $env:LOCALAPPDATA 'benedict' }
# A library folder given without a name is named after the folder, so two folders never share settings.
if (-not $Name) { if ($Library) { $Name = (Split-Path $Library -Leaf) -replace '[^A-Za-z0-9_.-]', '-' } else { $Name = 'library' } }
if ($Name -notmatch '^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$') { throw "-Name is letters, digits, '-', '_' or '.'" }
$LibraryGiven = [bool]$Library
if (-not $Library) { $Library = Join-Path $Prefix $Name }
$Library = [IO.Path]::GetFullPath($Library)
if ($Start -and $Folder) { throw 'use -Start or -Folder, not both' }
$Bin = Join-Path $Prefix 'bin'
$Autostart = -not $NoAutostart -and $env:BENEDICT_AUTOSTART -ne '0'
if ($env:BENEDICT_SHARED -eq '1') { $Shared = $true }
# The first library keeps the plain names; every other library carries its name.
$Default = $Name -eq 'library'
$RunName = if ($Default) { 'BenedictRoom' } else { "BenedictRoom-$Name" }
$EnvScript = Join-Path $Prefix "$Name.env.ps1"
# Settings of your own (another embedding server, a judge, gate commands) go in the library's settings.env, one NAME=VALUE
# a line, read after the installer's and never written by it. The programs inside a shared library's sandbox may write the
# library's folder, so a shared library's settings sit beside the settings script instead.
$OwnSettings = if ($Shared) { Join-Path $Prefix "$Name.settings.env" } else { Join-Path $Library 'settings.env' }
$ListDir = Join-Path $env:LOCALAPPDATA 'benedict'
$List = Join-Path $ListDir 'libraries'
$Embedder = Join-Path $ListDir 'embedder'

function Say($text) { Write-Host "benedict: $text" }

function Read-List { if (Test-Path $List) { @(Get-Content $List | Where-Object { $_ }) } else { @() } }

# Yes, no, or nothing when nobody is there to answer.
function Get-Answer($question) {
    if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) { return $null }
    try { $answer = Read-Host "benedict: $question [Y/n]" } catch { return $null }
    return ($answer -eq '' -or $answer -match '^[Yy]')
}

# The git project this folder is in, unless it is the whole home folder kept in git.
function Get-Project {
    $ErrorActionPreference = 'Continue'
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) { return '' }
    $top = & git rev-parse --show-toplevel 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $top) { return '' }
    $top = [IO.Path]::GetFullPath($top)
    if ($top.TrimEnd('\') -eq [IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\')) { return '' }
    return $top
}

function Save-Checked($url, $file, $sha) {
    if ((Test-Path $file) -and (Get-FileHash -Algorithm SHA256 $file).Hash -eq $sha) { return }
    # In a console curl.exe (Windows 10 and later) shows a bar for a download that can take minutes; Windows PowerShell's
    # own progress bar makes the download many times slower, so without curl.exe it stays quiet.
    $curl = Get-Command curl.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($curl -and -not [Console]::IsErrorRedirected) {
        & $curl.Source -fL --progress-bar -C - -o "$file.part" $url
        if ($LASTEXITCODE -ne 0) { throw "download failed: $url" }
    } else {
        $ProgressPreference = 'SilentlyContinue'
        Invoke-WebRequest -UseBasicParsing $url -OutFile "$file.part"
    }
    if ((Get-FileHash -Algorithm SHA256 "$file.part").Hash -ne $sha) { Remove-Item -Force "$file.part"; throw "SHA-256 mismatch for $url" }
    Move-Item -Force "$file.part" $file
}

# The server build of the Docker installation (compose.yaml) and the same model in 8 bits, as in install.sh.
function Install-Embedder {
    $serverArgs = Join-Path $Embedder 'server.args'
    if (Test-Path $serverArgs) { return }
    New-Item -ItemType Directory -Force -Path $Embedder | Out-Null
    Say 'downloading the embedding server and its model for search by meaning (340 MB, once)'
    $zip = Join-Path $Embedder 'server.zip'
    $model = Join-Path $Embedder 'embeddinggemma-2-Q8_0.gguf'
    Save-Checked 'https://github.com/ggml-org/llama.cpp/releases/download/b12464/llama-b12464-bin-win-cpu-x64.zip' $zip '2bc4bfd76278c57cc528d150a7ffc598d2ba3c4ec0c6f2ec1963fc492217442d'
    Save-Checked 'https://huggingface.co/ggml-org/embeddinggemma-2-GGUF/resolve/6ea3e3a309d12a4779cfda98b8c19800d2d5da71/embeddinggemma-2-Q8_0.gguf' $model '2188ac1deca4b77dffefd603c2776a9d76d9d74ec01841392982ebb840b09135'
    Expand-Archive -Path $zip -DestinationPath (Join-Path $Embedder 'llama-b12464') -Force
    $server = Get-ChildItem -Path $Embedder -Recurse -Filter llama-server.exe | Select-Object -First 1
    if (-not $server) { throw 'the archive holds no llama-server.exe' }
    # A system too old for the build says so here.
    $ErrorActionPreference = 'Continue'
    & $server.FullName --version *> $null
    if ($LASTEXITCODE -ne 0) { throw "llama-server.exe does not run here ($LASTEXITCODE)" }
    $ErrorActionPreference = 'Stop'
    # Behind whatever else the PC does: half of its processors, at a low priority (the room sets it).
    $threads = [int][Math]::Ceiling([Environment]::ProcessorCount / 2)
    [IO.File]::WriteAllLines($serverArgs, [string[]]@($server.FullName, '-m', $model, '--embedding', '--pooling', 'mean',
        '-c', '2048', '-b', '2048', '-ub', '2048', '--host', '127.0.0.1', '--port', '18439', '-t', "$threads"))
}

# The user's Path is read and written unexpanded, so entries such as %USERPROFILE%\bin stay as they were.
# Setting LIBRARY_CONFIG afterwards tells open programs that the environment changed.
function Set-UserPath([bool]$add) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $raw = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        # The rest stays to the letter: a Path often ends in ';', and removing gives back what was there before.
        $value = @(($raw -split ';') | Where-Object { $_ -ne $Bin }) -join ';'
        if ($add) { $value = if (-not $value) { $Bin } elseif ($value.EndsWith(';')) { "$value$Bin;" } else { "$value;$Bin" } }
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
        foreach ($var in 'LIBRARY_CONFIG', 'LIBRARY_DB', 'LIBRARY_ROOM_SOCKET', 'LIBRARY_SHARED', 'LIBRARY_CARE', 'LIBRARY_EMBED_URL', 'LIBRARY_EMBED_MODEL', 'LIBRARY_EMBED_SERVER') { [Environment]::SetEnvironmentVariable($var, $null, 'User') }
    }
    if ($rest.Count -gt 0) {
        Say "removed the settings of the library in $Library and kept the library; the programs stay for the other libraries"
        return
    }
    # The embedding server ends with its room; its files are free a moment later.
    $running = @(Get-Process benedict, llama-server -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Bin*" -or $_.Path -like "$Embedder*" })
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    foreach ($process in $running) { [void]$process.WaitForExit(10000) }
    Set-UserPath $false
    foreach ($dir in $Bin, $Embedder) { if (Test-Path $dir) { Remove-Item -Recurse -Force $dir } }
    Say "removed $Bin, its PATH entry and settings; the library in $Library is kept"
    return
}

if (-not $Start -and -not $Folder -and -not (Test-Path (Join-Path $Library 'library.json'))) {
    $project = Get-Project
    if ($project) {
        Say "this folder is the project $project. Its .md and .txt documents can be your library. They are only read and"
        Say 'stay on this PC; lines an agent reads from it go to the model the agent uses (Anthropic, OpenAI, ...).'
        $answer = Get-Answer 'use its documents?'
        if ($answer) { $Folder = $project }
        elseif ($null -eq $answer) { Say "nobody was there to answer, so they stay out; to use them run this again with -Folder '$project'" }
    }
}
if (-not $Start) { $Start = 'empty' }

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$work = Join-Path ([IO.Path]::GetTempPath()) ('benedict-install-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    if ($Archive) {
        $zip = (Resolve-Path $Archive).Path
        $sums = Join-Path (Split-Path $zip) 'SHA256SUMS'
    } else {
        if (-not $Version) { $Version = $Release }
        $base = "https://github.com/$Repo/releases/download/v$Version"
        $zip = Join-Path $work "benedict-$Version-$Target.zip"
        $sums = Join-Path $work 'SHA256SUMS'
        Say "downloading Benedict $Version"
        try {
            Invoke-WebRequest -UseBasicParsing "$base/benedict-$Version-$Target.zip" -OutFile $zip
            Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile $sums
        } catch { throw "Benedict $Version for $Target could not be downloaded from $base" }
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
    # An older program lacks options this installer passes it (init --folder, ...): stop before anything is replaced.
    $got = (& (Join-Path $unpacked.FullName 'benedict.exe') --version | ConvertFrom-Json).version
    if ([version]$got -lt [version]$Release) {
        throw "this installer is for Benedict $Release and $zipName holds $got; install $got with its own installer: https://raw.githubusercontent.com/$Repo/v$got/install.ps1"
    }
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

    # By itself it comes when two thirds of the memory hold the 2 GiB the server may take, as in the Docker installation.
    if (-not $Semantic) {
        $memory = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
        if ($Shared) { $Semantic = 'off'; Say "search goes by words: a shared library's room runs in the sandbox and starts no other program" }
        elseif ($EmbedUrl -or $memory * 2 / 3 -ge 2GB) { $Semantic = 'on' }
        else { $Semantic = 'off'; Say 'search goes by words: this PC has too little memory for search by meaning (-Semantic on tries it)' }
    }
    if ($Semantic -eq 'on' -and $EmbedUrl) {
        Say "search goes by words and by meaning with the embedding server at $EmbedUrl; the text of the documents and questions goes to it"
    } elseif ($Semantic -eq 'on') {
        try {
            Install-Embedder
            Say 'search goes by words and by meaning; the room reads the documents for it in the background, on this PC only'
        } catch {
            $Semantic = 'off'
            Say "search goes by words: the embedding server could not be set up ($($_.Exception.Message)); run this again to try once more"
        }
    }

    $database = Join-Path $Library 'library.sqlite3'
    $settings = @(@('LIBRARY_CONFIG', $config), @('LIBRARY_DB', $database), @('LIBRARY_ROOM_SOCKET', $socket), @('LIBRARY_CARE', '1'))
    if ($Shared) { $settings += ,@('LIBRARY_SHARED', '1') }
    if ($Semantic -eq 'on' -and $EmbedUrl) {
        $settings += ,@('LIBRARY_EMBED_URL', $EmbedUrl)
        $settings += ,@('LIBRARY_EMBED_MODEL', $(if ($EmbedModel) { $EmbedModel } else { 'embeddinggemma-2' }))
    } elseif ($Semantic -eq 'on') {
        $settings += ,@('LIBRARY_EMBED_URL', 'http://127.0.0.1:18439')
        $settings += ,@('LIBRARY_EMBED_MODEL', 'embeddinggemma-2-Q8_0@6ea3e3a')
        $settings += ,@('LIBRARY_EMBED_SERVER', (Join-Path $Embedder 'server.args'))
    }
    $set = @($settings | ForEach-Object { $_[0] })
    $unset = @('LIBRARY_SHARED', 'LIBRARY_EMBED_URL', 'LIBRARY_EMBED_MODEL', 'LIBRARY_EMBED_SERVER' | Where-Object { $set -notcontains $_ })
    foreach ($pair in $settings) { Set-Item -Path ('env:' + $pair[0]) -Value $pair[1] }
    foreach ($var in $unset) { Remove-Item "Env:$var" -ErrorAction SilentlyContinue }
    if ($Default) {
        foreach ($pair in $settings) { [Environment]::SetEnvironmentVariable($pair[0], $pair[1], 'User') }
        foreach ($var in $unset) { [Environment]::SetEnvironmentVariable($var, $null, 'User') }
    }
    $lines = @($settings | ForEach-Object { '$env:' + $_[0] + " = '" + ($_[1] -replace "'", "''") + "'" })
    $lines += @($unset | ForEach-Object { "Remove-Item Env:$_ -ErrorAction SilentlyContinue" })
    # Each line of settings.env is a value and is never run; double or single quotes around a value are taken off.
    $lines += '& { $own = ''' + ($OwnSettings -replace "'", "''") + ''''
    $lines += 'if (Test-Path -LiteralPath $own) { foreach ($line in [IO.File]::ReadAllLines($own)) {'
    $lines += 'if ($line -match ''^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*?)\s*$'') { $name = $Matches[1]; $value = $Matches[2]'
    $lines += 'if ($value -match ''^"(.*)"$'' -or $value -match "^''(.*)''$") { $value = $Matches[1] }'
    $lines += '[Environment]::SetEnvironmentVariable($name, $value, ''Process'') } } } }'
    # With a byte order mark Windows PowerShell and PowerShell 7 read a path in any language the same.
    [IO.File]::WriteAllLines($EnvScript, [string[]]$lines, (New-Object Text.UTF8Encoding $true))

    $installed = (& $benedict --version | ConvertFrom-Json).version
    if (Test-Path $config) {
        Say "keeping the library in $Library"
        if ($Folder) { Say "for a library of $Folder of its own run this again with -Name NAME -Folder '$Folder'" }
    } elseif ($Folder) {
        $made = & $benedict init --folder $Folder
        if ($LASTEXITCODE -ne 0) { throw "benedict init failed in $Library" }
        Say "the library in $Library reads $(($made | ConvertFrom-Json).documents) document(s) of $Folder"
        Say 'ask for a past decision of that project: benedict search WORDS; the room follows its changes'
    } else {
        $initArgs = @('init')
        if ($Start -eq 'example') { $initArgs += '--demo' }
        & $benedict @initArgs | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "benedict init failed in $Library" }
        Say "created the $Start library in $Library"
    }
    if ($Autostart) {
        # The settings stay in their file: Windows documents 260 characters for a line here.
        $command = 'powershell.exe -NoProfile -WindowStyle Hidden -Command "iex (gc -Raw ''' + ($EnvScript -replace "'", "''") + "'); & '" + ($benedict -replace "'", "''") + "' room serve" + '"'
        Set-ItemProperty -Path $RunKey -Name $RunName -Value $command
        # Started now as at sign-in; a room already running for this library keeps it and this one ends.
        Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-WindowStyle', 'Hidden', '-Command', ("iex (gc -Raw '" + ($EnvScript -replace "'", "''") + "'); & '" + ($benedict -replace "'", "''") + "' room serve")
        Say "the room service ($Name) is running and starts at sign-in (-NoAutostart to leave it to you)"
    }
    Say "Benedict $installed is ready in $Bin"
    if (-not $Default) { Say "use this library in a PowerShell window with:  . '$EnvScript'" }
    if ($Shared) { Say 'a shared library: its room runs in the sandbox; give each caller a pass with: benedict gate pass add NAME'; Say "settings of your own go in $OwnSettings, which the programs inside the sandbox cannot write" }
    if (-not $Autostart) { Say 'start the room in another window:  benedict room serve' }
    Say 'then search and read:              benedict search WORDS  /  benedict read PAGE.md'
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
