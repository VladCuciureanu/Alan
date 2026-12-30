# Starts alan-port now and at every sign-in, for the ports given as <port>=<file>. No admin rights needed.
#
#   powershell -File crates\port\start-with-windows.ps1 -Program C:\gateways\alan-port\alan-port.exe `
#       23410=C:\gateways\my-game\port\address 23411=C:\gateways\other-game\port\address
#
# The program must stay where it is, and all ports have to be named each time: the list replaces the one from before.
#
# To undo: end alan-port in the Task Manager and delete "Alan port.lnk" from the folder that `shell:startup` opens.
param([Parameter(Mandatory)][string]$Program, [Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Ports)
$ErrorActionPreference = 'Stop'

$program = (Resolve-Path -LiteralPath $Program).ProviderPath
$me = "$env:USERDOMAIN\$env:USERNAME"

# The program gives up its rights when it starts: it can write only into folders that allow Windows' low trust level.
function Allow-LowTrust([string]$Folder) {
    icacls $Folder /grant "${me}:(OI)(CI)F" | Out-Null
    if ($LASTEXITCODE) { throw "cannot change the rights of $Folder" }
    icacls $Folder /setintegritylevel '(OI)(CI)Low' | Out-Null
    if ($LASTEXITCODE) { throw "cannot open $Folder to the program" }
}

foreach ($port in $Ports) {
    if ($port -notmatch '^\d+=(.+)$') { throw "expected <port>=<file>, not $port" }
    $folder = Split-Path $Matches[1]
    New-Item -ItemType Directory -Force $folder | Out-Null
    Allow-LowTrust $folder
}

$link = Join-Path ([Environment]::GetFolderPath('Startup')) 'Alan port.lnk'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
$shortcut.TargetPath = $program
$shortcut.Arguments = ($Ports | ForEach-Object { '"' + $_ + '"' }) -join ' '
$shortcut.WorkingDirectory = Split-Path $program
$shortcut.Save()

Get-Process alan-port -ErrorAction SilentlyContinue | Stop-Process
# Through the shell, so that it does not end with this window.
explorer.exe $link
Write-Host "Alan port starts with Windows: $link"
