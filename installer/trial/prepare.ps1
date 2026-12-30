<#
Puts everything that test-admin.ps1 needs into one folder for a virtual machine. Needs Node, and `npm ci` done in worker\.

    installer\trial\prepare.ps1 -Installer <file>
#>
param([Parameter(Mandatory)] [string] $Installer, [string] $Out)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
if (-not $Out) { $Out = "$repo\target\admin-test" }
$Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$Out\trial", "$Out\harness", "$Out\worker" | Out-Null
Copy-Item -LiteralPath $Installer $Out
Copy-Item "$repo\installer\test-admin.ps1", (Get-Command node).Source $Out
Copy-Item "$PSScriptRoot\desk.mjs" "$Out\trial"
Copy-Item "$repo\harness\worker.mjs" "$Out\harness"
Copy-Item "$repo\worker\src", "$repo\worker\scripts", "$repo\worker\node_modules" "$Out\worker" -Recurse
Copy-Item "$repo\worker\wrangler.jsonc", "$repo\worker\tsconfig.json", "$repo\worker\package.json" "$Out\worker"
# The front desk's program needs them, and a new Windows does not have them.
$workerd = Split-Path (Get-ChildItem "$Out\worker\node_modules" -Recurse -Filter workerd.exe | Select-Object -First 1).FullName
Copy-Item "$env:SystemRoot\System32\msvcp140.dll", "$env:SystemRoot\System32\vcruntime140.dll", "$env:SystemRoot\System32\vcruntime140_1.dll" $workerd
"Copy this folder into the VM: $Out"
