<#
Lets programs of the signed-in user use the test VM "alan-friend" while this window is open. It needs admin rights,
because Hyper-V does; install-helper.ps1 gives them once and for all. It starts the VM. What it takes orders for:

    screen          a picture of the VM's screen
    text, key       typing in the VM
    click           clicking in the VM
    run             a command inside the VM, never on this PC; Windows allows it only once the VM's user has a password
    outside, home   moves the VM to the phone's hotspot and back (outside.ps1, as it was when this window opened)

Close the window to end it; it also ends by itself after four hours. Every order is shown here.
-Rehearse tries the connection without admin rights; only "hello" works then.
#>
param([switch] $Rehearse, [int] $Hours = 4)
$ErrorActionPreference = 'Stop'
$name = 'alan-friend'
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $Rehearse) {
    if (-not ([Security.Principal.WindowsPrincipal]$me).IsInRole('Administrators')) { throw 'needs admin rights' }
    if ((Get-VM -Name $name).State -ne 'Running') { Start-VM -Name $name }
}
$move = [scriptblock]::Create([IO.File]::ReadAllText("$PSScriptRoot\outside.ps1"))
Add-Type -AssemblyName System.Drawing

function Get-Device([string] $class) {
    Get-CimInstance -Namespace root\virtualization\v2 -ClassName $class -Filter "SystemName='$((Get-VM -Name $name).Id.ToString().ToUpper())'"
}

function Get-Screen([int] $width = 1024, [int] $height = 768) {
    $id = (Get-VM -Name $name).Id.ToString().ToUpper()
    $service = Get-WmiObject -Namespace root\virtualization\v2 -Class Msvm_VirtualSystemManagementService
    $settings = Get-WmiObject -Namespace root\virtualization\v2 -Class Msvm_VirtualSystemSettingData -Filter "InstanceID='Microsoft:$id'"
    $data = $service.GetVirtualSystemThumbnailImage($settings, $width, $height).ImageData
    if (-not $data) { throw 'no picture: is the VM running?' }
    $picture = New-Object Drawing.Bitmap $width, $height, ([Drawing.Imaging.PixelFormat]::Format16bppRgb565)
    $area = New-Object Drawing.Rectangle 0, 0, $width, $height
    $bits = $picture.LockBits($area, 'WriteOnly', $picture.PixelFormat)
    [Runtime.InteropServices.Marshal]::Copy([byte[]]$data, 0, $bits.Scan0, [Math]::Min($data.Length, $bits.Stride * $height))
    $picture.UnlockBits($bits)
    $memory = New-Object IO.MemoryStream
    $picture.Save($memory, [Drawing.Imaging.ImageFormat]::Png)
    [Convert]::ToBase64String($memory.ToArray())
}

function Invoke-InVM([string] $command) {
    # The VM's user has no password.
    $user = New-Object Management.Automation.PSCredential 'friend', (New-Object Security.SecureString)
    $job = Invoke-Command -VMName $name -Credential $user -AsJob -ArgumentList $command -ScriptBlock {
        param($text) & ([scriptblock]::Create($text)) *>&1 | Out-String -Width 200
    }
    try {
        if (-not (Wait-Job $job -Timeout 110)) { throw 'the command took longer than 110 seconds' }
        "$(Receive-Job $job)"
    } finally { Remove-Job $job -Force }
}

function Invoke-Order($order) {
    if ($Rehearse -and $order.do -ne 'hello') { throw 'only a rehearsal' }
    switch ($order.do) {
        'hello' { 'here' }
        'screen' { Get-Screen }
        'text' { [void](Invoke-CimMethod (Get-Device Msvm_Keyboard) -MethodName TypeText -Arguments @{ asciiText = [string]$order.text }); 'typed' }
        'key' {
            # Several codes are held together, such as Windows and R.
            $keyboard = Get-Device Msvm_Keyboard
            $codes = @($order.codes | ForEach-Object { [uint32]$_ })
            foreach ($c in $codes) { [void](Invoke-CimMethod $keyboard -MethodName PressKey -Arguments @{ keyCode = $c }) }
            [array]::Reverse($codes)
            foreach ($c in $codes) { [void](Invoke-CimMethod $keyboard -MethodName ReleaseKey -Arguments @{ keyCode = $c }) }
            'pressed'
        }
        'click' {
            # In pixels of the picture, which is as large as the VM's screen.
            $mouse = Get-Device Msvm_SyntheticMouse
            [void](Invoke-CimMethod $mouse -MethodName SetAbsolutePosition -Arguments @{ horizontalPosition = [int]$order.x; verticalPosition = [int]$order.y })
            [void](Invoke-CimMethod $mouse -MethodName ClickButton -Arguments @{ buttonIndex = [uint32]1 })
            'clicked'
        }
        'run' { Invoke-InVM $order.command }
        'outside' { "$(& $move)" }
        'home' { "$(& $move -AtHome)" }
        default { throw 'unknown order' }
    }
}

# Only this user may connect, and nobody over the network.
$rules = New-Object IO.Pipes.PipeSecurity
$rules.AddAccessRule((New-Object IO.Pipes.PipeAccessRule ((New-Object Security.Principal.SecurityIdentifier 'S-1-5-2'), 'FullControl', 'Deny')))
$rules.AddAccessRule((New-Object IO.Pipes.PipeAccessRule ($me.User, 'FullControl', 'Allow')))
$pipe = New-Object IO.Pipes.NamedPipeServerStream 'alan-friend-vm', 'InOut', 1, 'Byte', 'Asynchronous', 65536, 65536, $rules
$end = (Get-Date).AddHours($Hours)
"Programs of this user can use the VM $name now through ask.ps1, and move it to the hotspot and back. Nothing else on this PC. Close this window to end that."
try {
    while ((Get-Date) -lt $end) {
        $wait = $pipe.WaitForConnectionAsync()
        while (-not $wait.Wait(1000)) { if ((Get-Date) -ge $end) { return } }
        try {
            $reader = New-Object IO.StreamReader $pipe, (New-Object Text.UTF8Encoding $false), $false, 4096, $true
            $order = $reader.ReadLine() | ConvertFrom-Json
            "{0:HH:mm:ss}  {1} {2}" -f (Get-Date), $order.do, "$($order.text)$($order.command)$($order.codes)" | Out-Host
            $answer = try { @{ ok = $true; answer = [string](Invoke-Order $order) } } catch { @{ ok = $false; answer = "$_" } }
            $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json $answer -Compress) + "`n")
            $pipe.Write($bytes, 0, $bytes.Length)
            $pipe.WaitForPipeDrain()
        } catch { "          $_" | Out-Host }
        $pipe.Disconnect()
    }
} finally { $pipe.Dispose() }
