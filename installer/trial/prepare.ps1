<#
Puts everything that test-admin.ps1 needs into one folder for a virtual machine. Needs Node, and `npm ci` done in front-desk\.

    installer\trial\prepare.ps1 -Installer <file>
#>
param([Parameter(Mandatory)] [string] $Installer, [string] $Out)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
if (-not $Out) { $Out = "$repo\target\admin-test" }
$Installer = (Resolve-Path -LiteralPath $Installer).ProviderPath
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$Out\trial", "$Out\tests", "$Out\front-desk" | Out-Null
Copy-Item -LiteralPath $Installer $Out
Copy-Item "$repo\installer\test-admin.ps1", (Get-Command node).Source $Out
Copy-Item "$PSScriptRoot\desk.mjs" "$Out\trial"
Copy-Item "$repo\tests\front-desk.mjs" "$Out\tests"
Copy-Item "$repo\front-desk\src", "$repo\front-desk\scripts", "$repo\front-desk\node_modules" "$Out\front-desk" -Recurse
Copy-Item "$repo\front-desk\wrangler.jsonc", "$repo\front-desk\tsconfig.json", "$repo\front-desk\package.json" "$Out\front-desk"
# The front desk's program needs them, and a new Windows does not have them.
$workerd = Split-Path (Get-ChildItem "$Out\front-desk\node_modules" -Recurse -Filter workerd.exe | Select-Object -First 1).FullName
Copy-Item "$env:SystemRoot\System32\msvcp140.dll", "$env:SystemRoot\System32\vcruntime140.dll", "$env:SystemRoot\System32\vcruntime140_1.dll" $workerd
"Copy this folder into the VM: $Out"
