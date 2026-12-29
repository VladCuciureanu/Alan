#Requires -RunAsAdministrator
<#
Creates the VM "alan-friend", which stands for a friend's PC, and installs Windows in it over this PC's own connection.
Everything lies in one folder. It changes nothing else on this PC; remove.ps1 takes it all away again.
#>
param([Parameter(Mandatory)] [string] $Windows, [Parameter(Mandatory)] [string] $Sha256, [Parameter(Mandatory)] [string] $Disc,
    [Parameter(Mandatory)] [string] $Folder)
$ErrorActionPreference = 'Stop'
$name = 'alan-friend'
if (Get-VM -Name $name -ErrorAction SilentlyContinue) { throw "a VM $name exists already: run remove.ps1 first" }
if (Test-Path $Folder) { throw "$Folder exists already" }
if ((Get-PSDrive ($Folder.Substring(0, 1))).Free -lt 50GB) { throw 'less than 50 GB free' }
'Checking the Windows file...'
if ((Get-FileHash $Windows -Algorithm SHA256).Hash -ne $Sha256) { throw 'the Windows file is not the one that Microsoft published' }

New-Item -ItemType Directory $Folder | Out-Null
$vm = New-VM -Name $name -Generation 2 -Path $Folder -MemoryStartupBytes 6GB -NewVHDPath "$Folder\disk.vhdx" -NewVHDSizeBytes 64GB -SwitchName 'Default Switch'
Set-VM $vm -ProcessorCount 4 -StaticMemory -AutomaticStartAction Nothing -AutomaticStopAction ShutDown -CheckpointType Disabled
Set-VMKeyProtector -VMName $name -NewLocalKeyProtector
Enable-VMTPM -VMName $name
$dvd = Add-VMDvdDrive -VMName $name -Path $Windows -Passthru
Add-VMDvdDrive -VMName $name -Path $Disc
Set-VMFirmware -VMName $name -FirstBootDevice $dvd
Start-VM $vm
Start-Process vmconnect.exe -ArgumentList 'localhost', $name
# The disc starts only if a key is pressed in its first seconds.
$keyboard = Get-CimInstance -Namespace root\virtualization\v2 -ClassName Msvm_Keyboard -Filter "SystemName='$($vm.Id.ToString().ToUpper())'"
foreach ($i in 1..12) {
    try { Invoke-CimMethod $keyboard -MethodName TypeKey -Arguments @{ keyCode = [uint32]0x20 } | Out-Null } catch { }
    Start-Sleep -Milliseconds 700
}
'Windows installs itself now. It is ready when its desktop appears, with Alan in Downloads.'
