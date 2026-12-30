<#
Tries release.ps1 with throwaway keys, and shows its result to the code in Alan that checks updates.

    installer\test-release.ps1 -Installer <a finished installer>

Needs `npm ci` and `npm run build` done in app\. Everything is made in a new folder under %TEMP% and deleted afterwards.
#>
param([Parameter(Mandatory)] [string] $Installer)
$ErrorActionPreference = 'Stop'
$temp = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "alan-release-$([guid]::NewGuid())")).FullName
$Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath
$before = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD, $env:ALAN_TEST_RELEASE, $env:ALAN_TEST_KEY

function New-ThrowawayKey([string] $name) {
    Push-Location "$PSScriptRoot\..\app"
    try {
        # Not shown: what it prints is meant for real keys.
        npx --no-install tauri signer generate --ci --password throwaway --write-keys "$temp\$name" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'no key' }
    } finally { Pop-Location }
}

function Test-Refused([string] $what, [string] $why, [hashtable] $options) {
    try { & "$PSScriptRoot\release.ps1" @options -Out "$temp\refused" | Out-Null } catch {
        if ("$_" -notmatch $why) { throw "$what was refused for another reason: $_" }
        if (Test-Path "$temp\refused") { throw "$what left files behind" }
        return "ok      $what is refused"
    }
    throw "$what was not refused"
}

# A copy with the note that build.ps1 would write for this key.
function New-Installer([string] $folder, [string] $key, [string] $list = 'https://desk.example.com/updates.json', [string] $name = (Split-Path $Installer -Leaf)) {
    New-Item -ItemType Directory "$temp\$folder" | Out-Null
    Copy-Item -LiteralPath $Installer "$temp\$folder\$name"
    $record = @{ sha256 = (Get-FileHash "$temp\$folder\$name").Hash; updateList = $list; updateKey = $key; public = $true }
    [IO.File]::WriteAllText("$temp\$folder\$name.build.json", ($record | ConvertTo-Json))
    "$temp\$folder\$name"
}

try {
    New-ThrowawayKey 'one'
    New-ThrowawayKey 'two'
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'throwaway'
    . "$PSScriptRoot\update-key.ps1"
    $one = Read-UpdateKey "$temp\one.pub"
    $good = New-Installer 'good' $one
    & "$PSScriptRoot\release.ps1" -Installer $good -PrivateKey "$temp\one" -UpdateKey "$temp\one.pub" -Out "$temp\out" | Out-Null
    $env:ALAN_TEST_RELEASE = "$temp\out"
    $env:ALAN_TEST_KEY = $one
    Push-Location "$PSScriptRoot\.."
    try {
        $ErrorActionPreference = 'Continue'
        cargo test -q -p alan-app --features custom-protocol the_release_tool -- --ignored --exact update::tests::the_release_tool_makes_what_alan_accepts
        if ($LASTEXITCODE -ne 0) { throw 'Alan refuses what release.ps1 made' }
    } finally {
        $ErrorActionPreference = 'Stop'
        Pop-Location
    }
    'ok      Alan accepts what release.ps1 made'

    Test-Refused 'the key of somebody else' 'does not belong' @{ Installer = $good; PrivateKey = "$temp\two"; UpdateKey = "$temp\one.pub" }
    Test-Refused 'an installer for another key' 'for another update key' @{ Installer = $good; PrivateKey = "$temp\two"; UpdateKey = "$temp\two.pub" }
    Test-Refused 'an installer without updates' 'built without' @{ Installer = (New-Installer 'without' '' ''); PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
    $changed = New-Installer 'changed' $one
    [IO.File]::AppendAllText($changed, 'x')
    Test-Refused 'an installer that was changed later' 'changed after' @{ Installer = $changed; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
    $alone = New-Installer 'alone' $one
    Remove-Item "$alone.build.json"
    Test-Refused 'an installer without its note' 'is missing' @{ Installer = $alone; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
    Test-Refused 'a private key in the place of the public one' 'not the public key' @{ Installer = $good; PrivateKey = "$temp\one"; UpdateKey = "$temp\one" }
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'wrong'
    Test-Refused 'a wrong password' 'could not be signed' @{ Installer = $good; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'throwaway'
    $renamed = New-Installer 'renamed' $one -name 'Alan_9.9.9_x64-setup.exe'
    Test-Refused 'an installer with another version in its name' 'contains Alan' @{ Installer = $renamed; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD, $env:ALAN_TEST_RELEASE, $env:ALAN_TEST_KEY = $before
    Remove-Item -Recurse -Force -LiteralPath $temp
}
