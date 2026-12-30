<#
Tries release.ps1 with throwaway keys, and shows its result to the code in Alan that checks updates.

    C:\src\alan\installer\test-release.ps1 -Installer <a finished installer>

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

try {
    New-ThrowawayKey 'one'
    New-ThrowawayKey 'two'
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'throwaway'
    & "$PSScriptRoot\release.ps1" -Installer $Installer -PrivateKey "$temp\one" -UpdateKey "$temp\one.pub" -Out "$temp\out" | Out-Null
    . "$PSScriptRoot\update-key.ps1"
    $env:ALAN_TEST_RELEASE = "$temp\out"
    $env:ALAN_TEST_KEY = Read-UpdateKey "$temp\one.pub"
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

    Test-Refused 'the key of somebody else' 'does not belong' @{ Installer = $Installer; PrivateKey = "$temp\one"; UpdateKey = "$temp\two.pub" }
    Test-Refused 'a private key in the place of the public one' 'not the public key' @{ Installer = $Installer; PrivateKey = "$temp\one"; UpdateKey = "$temp\one" }
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'wrong'
    Test-Refused 'a wrong password' 'could not be signed' @{ Installer = $Installer; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'throwaway'
    Copy-Item -LiteralPath $Installer "$temp\Alan_9.9.9_x64-setup.exe"
    Test-Refused 'an installer with another version in its name' 'contains Alan' @{ Installer = "$temp\Alan_9.9.9_x64-setup.exe"; PrivateKey = "$temp\one"; UpdateKey = "$temp\one.pub" }
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD, $env:ALAN_TEST_RELEASE, $env:ALAN_TEST_KEY = $before
    Remove-Item -Recurse -Force -LiteralPath $temp
}
