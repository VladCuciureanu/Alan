<#
Fetches Wintun from its makers and answers with the path of wintun.dll for amd64:

    installer\get-wintun.ps1 -Out <new folder>

Only the one file is accepted that this version of Alan was tried with. build.ps1 checks the signature of its makers as well.
#>
param(
    [Parameter(Mandatory)] [string] $Out,
    [uri] $From = 'https://www.wintun.net/builds/wintun-0.14.1.zip'
)
$ErrorActionPreference = 'Stop'
$sha256 = 'E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE'
if (Test-Path -LiteralPath $Out) { throw "$Out exists already" }
$Out = (New-Item -ItemType Directory $Out).FullName

[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$web = New-Object Net.WebClient
try { $web.DownloadFile($From, "$Out\wintun.zip") } finally { $web.Dispose() }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead("$Out\wintun.zip")
try {
    $entry = $zip.GetEntry('wintun/bin/amd64/wintun.dll')
    if (-not $entry) { throw 'wintun.dll for amd64 is not in the archive' }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, "$Out\wintun.dll")
} finally { $zip.Dispose() }
Remove-Item -LiteralPath "$Out\wintun.zip"
$found = (Get-FileHash -LiteralPath "$Out\wintun.dll").Hash
if ($found -ne $sha256) {
    Remove-Item -Recurse -LiteralPath $Out
    throw "This is another wintun.dll than expected: $found"
}
"$Out\wintun.dll"
