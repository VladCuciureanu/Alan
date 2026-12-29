# Runs in the VM at the first sign-in: puts the installer into Downloads, marked as downloaded, so that Windows warns as at a friend's.
$to = "$env:USERPROFILE\Downloads"
Get-ChildItem "$PSScriptRoot\Alan_*_x64-setup.exe" | ForEach-Object {
    $file = Join-Path $to $_.Name
    Copy-Item $_.FullName $file
    Set-ItemProperty $file IsReadOnly $false
    Set-Content $file -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3"
}
