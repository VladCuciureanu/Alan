<#
Lets programs of the signed-in user open helper.ps1 without Windows asking each time. Needs a PowerShell with admin rights, once.

It copies the helper to a folder that only administrators can change, and makes a scheduled task "Alan VM helper" that runs this copy
with admin rights when somebody of this user asks for it:

    schtasks /run /tn "Alan VM helper"

The helper takes orders only for the test VM, shows them in its window, and ends after four hours or when that is closed.
Run this again after a change to helper.ps1 or outside.ps1. -Remove takes everything back.
#>
#Requires -RunAsAdministrator
param([switch] $Remove)
$ErrorActionPreference = 'Stop'
$task = 'Alan VM helper'
$folder = Join-Path $env:ProgramFiles 'Alan VM helper'
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name

Get-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
if (Test-Path -LiteralPath $folder) { Remove-Item -LiteralPath $folder -Recurse -Force }
if ($Remove) { return 'The helper is gone. The VM stays.' }

New-Item -ItemType Directory $folder | Out-Null
Copy-Item "$PSScriptRoot\helper.ps1", "$PSScriptRoot\outside.ps1" $folder
$powershell = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
$action = New-ScheduledTaskAction -Execute $powershell -Argument "-NoProfile -ExecutionPolicy Bypass -File `"$folder\helper.ps1`"" -WorkingDirectory $folder
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Hours 5) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName $task -Action $action -Principal $principal -Settings $settings | Out-Null
Start-ScheduledTask -TaskName $task
"Done: programs of $user can open the helper now. It has just been opened."
