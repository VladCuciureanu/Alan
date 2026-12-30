<#
Builds Alan's installer for Windows. From the root of the repository:

    installer\build.ps1 -Wintun <wintun.dll> -UpdateList https://... -UpdateKey <file>.pub

The result knows no front desk, brings no certificate, and is fit for the public. Without -UpdateList and -UpdateKey this Alan
never updates himself; UPDATES.md explains both. wintun.dll for amd64 is in the zip from https://www.wintun.net.

Needs Rust, Node, and `npm ci` done in app\. Tauri would download NSIS where it is missing; this stops before that,
unless -AllowDownload is given.

Only for tests and for friends who know you:
-RootCertificate   the installer adds this certificate to Windows
-Control           address of a front desk that is used without an invite
-NotPublic         allows these two together with -UpdateList. Never publish such an installer
#>
param(
    [Parameter(Mandatory)] [string] $Wintun,
    [ValidatePattern('^https://')] [string] $UpdateList,
    [string] $UpdateKey,
    [string] $RootCertificate,
    [string] $Control,
    [switch] $NotPublic,
    [string] $Out,
    [switch] $AllowDownload
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
$target = Join-Path $repo 'target\installer'
$files = Join-Path $target 'files'
if (-not $Out) { $Out = $target }

function Invoke-Program([string] $what, [scriptblock] $run) {
    # Programs report progress as errors, which must not end the script.
    $ErrorActionPreference = 'Continue'
    & $run
    if ($LASTEXITCODE -ne 0) { throw "$what failed ($LASTEXITCODE)" }
}

if ([bool]$UpdateList -ne [bool]$UpdateKey) { throw '-UpdateList and -UpdateKey belong together' }
# Who gets updates got this Alan from a public place, where nobody should have to trust somebody's certificate or address.
if ($UpdateList -and -not $NotPublic) {
    if ($RootCertificate) { throw 'A public installer brings no root certificate. If this one is not public, add -NotPublic' }
    if ($Control) { throw 'A public installer knows no front desk. If this one is not public, add -NotPublic' }
}
$updateKeyLine = ''
if ($UpdateKey) {
    . "$PSScriptRoot\update-key.ps1"
    $updateKeyLine = Read-UpdateKey $UpdateKey
}

# The driver's DLL: signed by its maker, unchanged, and for 64 bits.
$signature = Get-AuthenticodeSignature -LiteralPath $Wintun
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )O=WireGuard LLC(,|$)') {
    throw "$Wintun is not signed by WireGuard LLC ($($signature.Status))"
}
$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Wintun))
if ([BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3c) + 4) -ne 0x8664) { throw "$Wintun is not for x64" }

$tauri = Join-Path $env:LOCALAPPDATA 'tauri'
if (-not $AllowDownload -and -not ((Test-Path "$tauri\NSIS-3.13\makensis.exe") -and (Test-Path "$tauri\NSIS-plugins\nsis_tauri_utils-0.6.1"))) {
    throw "NSIS is not in $tauri. Tauri would download it from GitHub: allow that with -AllowDownload"
}

Remove-Item -Recurse -Force $files -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $files, $Out | Out-Null
# The bytes that were checked, not whatever the file holds by now.
[IO.File]::WriteAllBytes("$files\wintun.dll", $bytes)
Copy-Item "$PSScriptRoot\old-roots.txt" $files
[IO.File]::WriteAllText("$files\LICENSE.txt", [IO.File]::ReadAllText("$repo\LICENSE") + "`n`n" + [IO.File]::ReadAllText("$repo\LICENSE-EXCEPTION.md"))
if ($RootCertificate) { Copy-Item -LiteralPath $RootCertificate "$files\root.crt" }
# Most licences want their text to come along.
Invoke-Program 'third-party.mjs' { node "$PSScriptRoot\third-party.mjs" --texts "$files\THIRD-PARTY.txt" }

# Beside the first and the last page. The installer has no other decoration, because decorated ones look like malware.
# panel.png is panel.svg at twice its size, for screens with scaling; the installer takes only BMP.
Add-Type -AssemblyName System.Drawing
$panel = [Drawing.Image]::FromFile("$PSScriptRoot\panel.png")
$panel.Save("$target\panel.bmp", [Drawing.Imaging.ImageFormat]::Bmp)
$panel.Dispose()

# Else the programs contain the folders of this PC, and with them the name of its user.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$flags = "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$repo=alan", '-Clink-arg=/PDBALTPATH:%_PDB%'

$before = $env:ALAN_CONTROL, $env:ALAN_UPDATE_LIST, $env:ALAN_UPDATE_KEY, $env:CARGO_TARGET_DIR, $env:CARGO_ENCODED_RUSTFLAGS
try {
    # An empty value removes the variable, which is how the programs notice that there is none.
    $env:ALAN_CONTROL = $Control
    $env:ALAN_UPDATE_LIST = $UpdateList
    $env:ALAN_UPDATE_KEY = $updateKeyLine
    $env:CARGO_TARGET_DIR = $target
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
    Push-Location $repo
    Invoke-Program 'cargo' { cargo build --release -p alan-service }
    # A new Windows does not have it, and the service would not start there.
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$target\release\alan-service.exe")) -match '(?i)(vcruntime|msvcp)\d+[_\d]*\.dll') {
        throw "alan-service.exe needs $($Matches[0])"
    }
    Copy-Item "$target\release\alan-service.exe" $files

    $resources = @{}
    Get-ChildItem $files | ForEach-Object { $resources[$_.FullName.Replace('\', '/')] = $_.Name }
    $config = @{
        bundle = @{
            targets = @('nsis')
            publisher = 'Alan'
            resources = $resources
            # Tauri registers it, and hooks.nsh corrects what that does to a program that has this ending already.
            fileAssociations = @(@{ ext = @('alan'); name = 'Alan.Code'; description = 'Invitation to Alan'; role = 'Viewer' })
            windows = @{
                # Otherwise the installer downloads Microsoft's into the user's folder and runs it with admin rights.
                webviewInstallMode = @{ type = 'skip' }
                nsis = @{
                    installMode = 'perMachine'
                    installerIcon = "$repo\app\src-tauri\icons\icon.ico".Replace('\', '/')
                    uninstallerIcon = "$repo\app\src-tauri\icons\icon.ico".Replace('\', '/')
                    sidebarImage = "$target\panel.bmp".Replace('\', '/')
                    customLanguageFiles = @{ English = "$PSScriptRoot\english.nsh".Replace('\', '/') }
                    installerHooks = "$PSScriptRoot\hooks.nsh".Replace('\', '/')
                }
            }
        }
    }
    # Without a byte order mark, which Tauri does not accept.
    [IO.File]::WriteAllText("$target\tauri.json", ($config | ConvertTo-Json -Depth 9))
    Set-Location "$repo\app"
    Remove-Item "$target\release\bundle\nsis\*.exe" -ErrorAction SilentlyContinue
    Invoke-Program 'tauri' { npx --no-install tauri build --ci --bundles nsis --config "$target\tauri.json" }
} finally {
    Pop-Location
    $env:ALAN_CONTROL, $env:ALAN_UPDATE_LIST, $env:ALAN_UPDATE_KEY, $env:CARGO_TARGET_DIR, $env:CARGO_ENCODED_RUSTFLAGS = $before
}
$made = @(Get-ChildItem "$target\release\bundle\nsis\*.exe")
if ($made.Count -ne 1) { throw 'expected one installer' }
Copy-Item $made[0].FullName $Out -Force
$file = Get-Item (Join-Path $Out $made[0].Name)
# For release.ps1, which cannot look into the installer. Not for uploading.
$record = [ordered]@{
    sha256 = (Get-FileHash $file.FullName).Hash
    updateList = $UpdateList
    updateKey = $updateKeyLine
    public = -not ($RootCertificate -or $Control)
}
[IO.File]::WriteAllText("$($file.FullName).build.json", ($record | ConvertTo-Json))
"$($file.FullName)  $([math]::Round($file.Length / 1MB, 1)) MB  SHA-256 $((Get-FileHash $file.FullName).Hash)"
