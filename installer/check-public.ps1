<#
Fails if a finished installer or the sources contain something private. Run it before every publication:

    installer\check-public.ps1 -Installer <file> -Private <list>

-Private is a text file outside of the repository with one value in each line, such as names, addresses, folders, keys and
project names. Lines that begin with # do not count, and capital or small letters make no difference. What was found is named by its line in
that list, never by its text, so the result can be shown to others.

It unpacks the installer, the uninstaller in it, and texts in Base64, and also refuses an installer with a certificate or one that build.ps1
does not call public. The window's pages are packed inside of Alan.exe, so they are read from app\dist and the sources. It does not look at Git's history.

-Sources is the folder of a Git repository if it is not this one. -Installer can be left out to check only the sources.
#>
param(
    [string] $Installer,
    [Parameter(Mandatory)] [string] $Private,
    [string] $Sources
)
$ErrorActionPreference = 'Stop'
if (-not $Sources) { $Sources = Split-Path $PSScriptRoot }
$latin = [Text.Encoding]::GetEncoding(28591)
$Sources = (Resolve-Path -LiteralPath $Sources).ProviderPath.TrimEnd('\')
$Private = (Resolve-Path -LiteralPath $Private).ProviderPath
foreach ($folder in $Sources, (Split-Path $PSScriptRoot)) {
    if ($Private.StartsWith("$folder\", 'OrdinalIgnoreCase')) { throw 'The list is itself private: keep it outside of the repository' }
}

# Bytes are searched as text with one character for each byte. In programs a text can also have two bytes for each character.
$values = New-Object System.Collections.ArrayList
function Add-Value([string] $value, [string] $name) {
    $wide = $latin.GetString([Text.Encoding]::Unicode.GetBytes($value))
    [void]$values.Add([pscustomobject]@{ Name = $name; Text = $latin.GetString([Text.Encoding]::UTF8.GetBytes($value)); Wide = $wide })
}
$number = 0
foreach ($line in [IO.File]::ReadAllLines($Private)) {
    $number++
    $line = $line.Trim()
    if (-not $line -or $line.StartsWith('#')) { continue }
    if ($line.Length -lt 4) { throw "Line $number of the list is shorter than 4 characters and would be found everywhere" }
    Add-Value $line "line $number of the list"
}
if (-not $values.Count) { throw 'The list is empty' }

$found = New-Object System.Collections.ArrayList
function Find-Values([string] $text, [string] $where, [bool] $lines) {
    foreach ($value in $values) {
        $at = $text.IndexOf($value.Text, [StringComparison]::OrdinalIgnoreCase)
        if ($at -lt 0) { $at = $text.IndexOf($value.Wide, [StringComparison]::OrdinalIgnoreCase); $wide = $true } else { $wide = $false }
        if ($at -lt 0) { continue }
        $place = if ($lines -and -not $wide) { ":$($text.Substring(0, $at).Split("`n").Count)" }
        [void]$found.Add("$where$place  $($value.Name)")
    }
}

# --- Sources

$ErrorActionPreference = 'Continue'
$names = @(& git -C $Sources -c core.quotePath=false ls-files --recurse-submodules)
if ($LASTEXITCODE -ne 0) { throw "$Sources is not a Git repository" }
$ErrorActionPreference = 'Stop'
if (Test-Path "$Sources\app\dist") {
    $names += Get-ChildItem -Recurse -File "$Sources\app\dist" | ForEach-Object { $_.FullName.Substring($Sources.Length + 1).Replace('\', '/') }
}
$read = 0
foreach ($name in $names) {
    Find-Values ($latin.GetString([Text.Encoding]::UTF8.GetBytes($name))) "name of $name" $false
    $path = Join-Path $Sources $name
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { continue }
    $text = $latin.GetString([IO.File]::ReadAllBytes($path))
    $read++
    Find-Values $text $name $true
    if ($text.Substring(0, [Math]::Min(8000, $text.Length)).Contains([string][char]0)) { continue }
    # Signed documents hold their content in Base64.
    $inside = foreach ($match in [regex]::Matches($text, '[A-Za-z0-9+/_-]{24,}')) {
        $packed = $match.Value.Replace('-', '+').Replace('_', '/')
        if ($packed.Length % 4 -eq 1) { continue }
        $latin.GetString([Convert]::FromBase64String($packed.PadRight([Math]::Ceiling($packed.Length / 4) * 4, '=')))
    }
    if ($inside) { Find-Values ($inside -join "`n") "$name, inside Base64" $false }
}
"$read files of the sources"

# --- Installer

if ($Installer) {
    $file = Get-Item -LiteralPath $Installer
    # Compilers like to write the folders of the PC into programs.
    Add-Value (Split-Path $env:USERPROFILE -NoQualifier) 'the folder of the Windows user'
    Add-Value $env:USERPROFILE.Replace('\', '/').Substring(2) 'the folder of the Windows user'
    Add-Value $Sources 'the folder of the sources'
    Add-Value $Sources.Replace('\', '/') 'the folder of the sources'

    Add-Type -Path "$PSScriptRoot\unpack.cs"
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    $parts = [AlanUnpack]::Parts($bytes)
    $programs = @($parts | Where-Object { $_.Length -gt 1MB -and $_[0] -eq 0x4d -and $_[1] -eq 0x5a })
    if ($programs.Count -lt 2) { throw "$($file.Name) could not be unpacked: Alan.exe and alan-service.exe should be in it" }
    Find-Values ($latin.GetString($bytes)) $file.Name $false
    $number = 0
    foreach ($part in $parts) {
        $number++
        $text = $latin.GetString($part)
        $about = if ($part.Length -gt 2 -and $part[0] -eq 0x4d -and $part[1] -eq 0x5a) { 'a program' } else { 'data' }
        $where = "$($file.Name), part $number ($about, $($part.Length) bytes)"
        Find-Values $text $where $false
        if ($text -match '-----BEGIN CERTIFICATE-----\s+[A-Za-z0-9+/]{40}') { [void]$found.Add("$where  a certificate") }
    }
    "$($parts.Count) parts of $($file.Name)"

    $record = "$($file.FullName).build.json"
    if (-not (Test-Path -LiteralPath $record)) { throw "$($file.Name).build.json is missing. build.ps1 writes it beside the installer" }
    $record = [IO.File]::ReadAllText($record) | ConvertFrom-Json
    if ($record.sha256 -ne (Get-FileHash -LiteralPath $file.FullName).Hash) { throw "$($file.Name) was changed after it was built" }
    if ($record.public -ne $true) { [void]$found.Add("$($file.Name)  was built with -RootCertificate or -Control") }
}

if ($found.Count) {
    $found
    throw "$($found.Count) private things found. Nothing may be published"
}
'Nothing private found'
