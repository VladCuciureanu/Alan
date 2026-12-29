#Requires -RunAsAdministrator
<# Removes the VM "alan-friend" with its disk and switch. The downloaded Windows file stays. #>
$ErrorActionPreference = 'Stop'
$name = 'alan-friend'
$vm = Get-VM -Name $name -ErrorAction SilentlyContinue
if ($vm) {
    $disk = (Get-VMHardDiskDrive -VMName $name).Path
    if ($vm.State -ne 'Off') { Stop-VM $vm -TurnOff -Force }
    Remove-VM $vm -Force
    # The folder that create.ps1 made, and only that.
    $folder = Split-Path $disk
    if ((Split-Path $disk -Leaf) -eq 'disk.vhdx' -and (Test-Path "$folder\$name")) { Remove-Item $folder -Recurse -Force }
}
# Windows sometimes refuses the first time, and leaves the switch without the card.
foreach ($i in 1..3) {
    try { Get-VMSwitch -Name 'alan-outside' -ErrorAction SilentlyContinue | Remove-VMSwitch -Force -ErrorAction Stop; break }
    catch { if ($i -eq 3) { throw }; Start-Sleep 5 }
}
if (Get-NetAdapter | Where-Object InterfaceDescription -like '*Multiplexor*') {
    'A "Network Bridge" is still there. If you did not make one yourself, delete it in Windows'' "Network Connections".'
}
'Removed.'
