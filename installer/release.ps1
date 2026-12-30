<#
Signs a finished installer and writes the version list, for a release that Alan updates himself to.

    C:\src\alan\installer\release.ps1 -Installer D:\...\Alan_0.4.0_x64-setup.exe `
        -PrivateKey <file> -UpdateKey <file>.pub -Out <new folder>

Asks for the password of the private key. Uploads nothing: UPDATES.md says what to do with the folder. Needs `npm ci`
done in app\.
#>
param(
    [Parameter(Mandatory)] [string] $Installer,
    [Parameter(Mandatory)] [string] $PrivateKey,
    [Parameter(Mandatory)] [string] $UpdateKey,
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\update-key.ps1"

$file = Get-Item -LiteralPath $Installer
if ($file.Name -notmatch '^Alan_(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)_x64-setup\.exe$') {
    throw "$($file.Name) is not named like an installer of Alan, and the name is signed"
}
$version = $Matches[1]
if ($file.Length -gt 100MB) { throw 'Alan does not download more than 100 MB' }
$inside = $file.VersionInfo.ProductVersion
if ("$inside".Trim() -ne $version -or "$($file.VersionInfo.ProductName)".Trim() -ne 'Alan') {
    throw "$($file.Name) contains $($file.VersionInfo.ProductName) $inside"
}
$PrivateKey = (Resolve-Path -LiteralPath $PrivateKey).ProviderPath
$key = Read-UpdateKey $UpdateKey
if (Test-Path -LiteralPath $Out) { throw "$Out exists already" }

# The signing program does not ask, and takes the password only from its command or its environment. There it is seen by
# no other user, and stays only until the end of this script.
$before = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
if ($null -eq $before) {
    $password = Read-Host 'Password of the private key' -AsSecureString
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [Net.NetworkCredential]::new('', $password).Password
}
$Out = (New-Item -ItemType Directory $Out).FullName

try {
    Copy-Item -LiteralPath $file.FullName $Out
    $copy = Join-Path $Out $file.Name
    Push-Location "$PSScriptRoot\..\app"
    try {
        npx --no-install tauri signer sign --private-key-path $PrivateKey --app-version $version $copy
        if ($LASTEXITCODE -ne 0) { throw 'It could not be signed. Was the password right?' }
    } finally { Pop-Location }

    $signature = Read-Packed ([IO.File]::ReadAllText("$copy.sig"))
    Remove-Item -LiteralPath "$copy.sig"
    $lines = $signature.Split("`n")
    # Every Alan out there would refuse it, without a word.
    if ((Get-KeyNumber $lines[1].Trim()) -ne (Get-KeyNumber $key)) { throw 'The private key does not belong to this public key' }
    if ($lines[2] -notmatch "\tfile:$([regex]::Escape($file.Name))(\t|$)" -or $lines[2] -notmatch "\tversion:$([regex]::Escape($version))(\t|$)") {
        throw "The signature does not name the file and its version: $($lines[2])"
    }
    $list = [ordered]@{ version = $version; signatures = [ordered]@{ 'windows-x86_64' = $signature } }
    # Without a byte order mark, which Alan does not accept.
    [IO.File]::WriteAllText("$Out\updates.json", ($list | ConvertTo-Json))
} catch {
    Remove-Item -Recurse -LiteralPath $Out
    throw
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $before
}
"Ready to upload, both files together: $Out"
