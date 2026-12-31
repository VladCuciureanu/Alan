<#
Makes two installers for trying an update in a VM: this version, and the same as the next one. Everything is made in a copy under
target\update-trial, with an update key that exists only there. Nothing is installed. docs/updates.md has the steps in the VM.

    installer\trial\update.ps1 -Build @{ Wintun = '<wintun.dll>' }

-Build: what build.ps1 needs besides the update's own values. Needs `npm ci` done in app\. The second time is quicker.
#>
param([Parameter(Mandatory)] [hashtable] $Build, [int] $Port = 8795)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$trial = "$repo\target\update-trial"
$copy = "$trial\source"
$out = "$trial\vm"

function Invoke-Program([string] $what, [scriptblock] $run) {
    $ErrorActionPreference = 'Continue'
    & $run
    if ($LASTEXITCODE -ne 0) { throw "$what failed ($LASTEXITCODE)" }
}

# Also what is not committed yet. The link to node_modules goes first and alone, so that nothing is deleted behind it.
if (Test-Path "$copy\app\node_modules") { [IO.Directory]::Delete("$copy\app\node_modules") }
New-Item -ItemType Directory -Force $copy | Out-Null
Get-ChildItem $copy -Exclude target | Remove-Item -Recurse -Force
Remove-Item $out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$out\old", "$out\new" | Out-Null
$names = & git -C $repo -c core.quotePath=false ls-files --cached --others --exclude-standard -- Cargo.toml Cargo.lock LICENSE LICENSE-EXCEPTION.md app crates service installer
foreach ($name in $names) {
    if (-not (Test-Path -LiteralPath "$repo\$name" -PathType Leaf)) { continue }
    New-Item -ItemType Directory -Force (Split-Path "$copy\$name") | Out-Null
    Copy-Item -LiteralPath "$repo\$name" "$copy\$name"
}
New-Item -ItemType Junction "$copy\app\node_modules" -Target "$repo\app\node_modules" | Out-Null

$manifest = "$copy\Cargo.toml"
$text = [IO.File]::ReadAllText($manifest)
if ($text -notmatch '(?m)^version = "(\d+)\.(\d+)\.(\d+)"') { throw 'no version in Cargo.toml' }
$old = $Matches[0]
$next = 'version = "{0}.{1}.{2}"' -f $Matches[1], $Matches[2], ([int]$Matches[3] + 1)

$before = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [guid]::NewGuid().ToString()
try {
    Remove-Item "$trial\key", "$trial\key.pub" -ErrorAction SilentlyContinue
    Push-Location "$repo\app"
    # Not shown: what it prints is meant for real keys.
    try { Invoke-Program 'making a key' { npx --no-install tauri signer generate --ci --password $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD --write-keys "$trial\key" | Out-Null } }
    finally { Pop-Location }
    $update = @{ UpdateList = "https://localhost:$Port/updates.json"; UpdateKey = "$trial\key.pub" }

    & "$copy\installer\build.ps1" @Build @update -Out "$out\old"
    [IO.File]::WriteAllText($manifest, $text.Replace($old, $next))
    & "$copy\installer\build.ps1" @Build @update -Out "$trial\next"
    $new = Get-ChildItem "$trial\next\Alan_*_x64-setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
    Remove-Item "$out\new"
    & "$copy\installer\release.ps1" -Installer $new.FullName -PrivateKey "$trial\key" -UpdateKey "$trial\key.pub" -Out "$out\new"
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $before
    # Nobody needs it any more.
    Remove-Item "$trial\key" -ErrorAction SilentlyContinue
}
Copy-Item "$PSScriptRoot\serve.ps1" $out
"Copy this folder into the VM: $out"
