#Requires -RunAsAdministrator
<#
Moves the VM to the wireless card, which must be connected to the phone's hotspot. While the VM has the card, this PC does not use it.
-AtHome puts the VM back to this PC's own connection and gives the card back.
#>
param([string] $Card = 'WiFi', [switch] $AtHome)
$ErrorActionPreference = 'Stop'
$name = 'alan-friend'; $switch = 'alan-outside'
if ($AtHome) {
    Connect-VMNetworkAdapter -VMName $name -SwitchName 'Default Switch'
    # Windows sometimes refuses the first time, and leaves the switch without the card.
    foreach ($i in 1..3) {
        try { Get-VMSwitch -Name $switch -ErrorAction SilentlyContinue | Remove-VMSwitch -Force -ErrorAction Stop; break }
        catch { if ($i -eq 3) { throw }; Start-Sleep 5 }
    }
    return 'The VM uses this PC''s own connection again.'
}
if ((Get-NetAdapter -Name $Card).Status -ne 'Up') { throw "$Card is not connected to the hotspot" }
if (-not (Get-VMSwitch -Name $switch -ErrorAction SilentlyContinue)) {
    New-VMSwitch -Name $switch -NetAdapterName $Card -AllowManagementOS $false | Out-Null
}
Connect-VMNetworkAdapter -VMName $name -SwitchName $switch
'The VM is on the hotspot now.'
