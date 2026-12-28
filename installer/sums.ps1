# Called by hooks.nsh while the installer is made: the SHA-256 of every file in it, as `alan-service.exe check` wants them.
param([Parameter(Mandatory)] [string] $App, [Parameter(Mandatory)] [string] $Out)
$ErrorActionPreference = 'Stop'
$files = @(Get-Item -LiteralPath $App) + @(Get-ChildItem -File (Join-Path (Split-Path $Out) 'files'))
$sums = $files | ForEach-Object { "$($_.Name)=$((Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash)" }
[IO.File]::WriteAllText($Out, $sums -join ' ')
