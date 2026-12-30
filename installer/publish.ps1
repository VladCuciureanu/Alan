<#
Signs the installer that GitHub built for a version, and publishes both as a release. Every Alan with updates finds it from then on.

    installer\publish.ps1 -Version 0.5.0 -PrivateKey <file> -Private <list>

Before: push the tag v0.5.0 and wait until "Release build" is done. Needs GitHub's program gh, signed in, and `npm ci` done in app\. Asks for the
password of the private key, which stays on this PC, and once more before anything is published. -Private is the list for check-public.ps1.
-Notes is a file with the text of the release; without it GitHub lists the changes.
#>
param(
    [Parameter(Mandatory)] [ValidatePattern('^\d+\.\d+\.\d+$')] [string] $Version,
    [Parameter(Mandatory)] [string] $PrivateKey,
    [Parameter(Mandatory)] [string] $Private,
    [string] $Notes,
    [string] $Repository = 'VladCuciureanu/Alan'
)
$ErrorActionPreference = 'Stop'
$tag = "v$Version"
$name = "Alan_${Version}_x64-setup.exe"

function Invoke-GitHub([string[]] $command) {
    # gh reports progress as errors, which must not end the script.
    $ErrorActionPreference = 'Continue'
    $answer = gh @command
    if ($LASTEXITCODE -ne 0) { throw "gh $($command[0]) $($command[1]) failed" }
    $answer
}

$commit = Invoke-GitHub 'api', "repos/$Repository/commits/$tag", '--jq', '.sha'
$run = Invoke-GitHub 'run', 'list', '--repo', $Repository, '--workflow', 'release.yml', '--branch', $tag, '--commit', $commit, '--status', 'success',
    '--limit', '1', '--json', 'databaseId', '--jq', '.[].databaseId'
if (-not $run) { throw "There is no finished release build for $tag" }

$temp = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "alan-publish-$([guid]::NewGuid())")).FullName
try {
    Invoke-GitHub 'run', 'download', $run, '--repo', $Repository, '--name', 'installer', '--dir', "$temp\built"
    # Made by this workflow, from this tag, and not changed since.
    Invoke-GitHub 'attestation', 'verify', "$temp\built\$name", '--repo', $Repository, '--signer-workflow',
        "$Repository/.github/workflows/release.yml", '--source-ref', "refs/tags/$tag", '--source-digest', $commit | Out-Null
    & "$PSScriptRoot\check-public.ps1" -Installer "$temp\built\$name" -Private $Private
    & "$PSScriptRoot\release.ps1" -Installer "$temp\built\$name" -PrivateKey $PrivateKey -UpdateKey "$PSScriptRoot\alan-update.key.pub" -Out "$temp\signed"

    "SHA-256 of ${name}: $((Get-FileHash -LiteralPath "$temp\signed\$name").Hash)"
    if ((Read-Host "Publish Alan $Version at github.com/$Repository, for everybody? Type the version to go on") -ne $Version) { throw 'Nothing was published' }
    # gh uploads to a draft and publishes it when both files are there, so no Alan sees half of a release.
    $text = if ($Notes) { '--notes-file', (Resolve-Path -LiteralPath $Notes).ProviderPath } else { '--generate-notes' }
    $release = 'release', 'create', $tag, "$temp\signed\$name", "$temp\signed\updates.json", '--repo', $Repository, '--verify-tag', '--latest',
        '--title', "Alan $Version"
    Invoke-GitHub ($release + $text)
} finally {
    Remove-Item -Recurse -LiteralPath $temp
}
