<#
Installs Alan on this PC, tries it, removes it, and shows that Windows is as it was before.

    1. As yourself, build an installer for the test (test key and test certificate, control service on this PC):
       cd C:\src\alan\installer
       .\build.ps1 -Control http://127.0.0.1:8793 `
           -Wintun 'C:\Program Files\Tailscale\wintun.dll' -RootCertificate <test root.crt>
    2. In a PowerShell with admin rights, signed in as the same user:
       powershell -ExecutionPolicy Bypass -File C:\src\alan\installer\test-admin.ps1 `
           -Installer <the installer> -TestRoot <test root.crt>

It asks nothing, does not restart Windows, and takes about eight minutes. It stops at once if an Alan is already
installed. Tailscale and other programs are only looked at. The log has no keys and no names of other devices.

-OnlyKey stops after the part about a user without admin rights, and cleans up as always.
-OnlyPipe tries the script's own functions without admin rights, on the pipe of a service started for tests
with $env:ALAN_ALL_ARE_ADMINS = 1.
#>
param(
    [string] $Installer,
    [string] $TestRoot,
    [int] $Port = 8793,
    [string] $Log = (Join-Path $env:TEMP ("alan-test-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date))),
    [string] $OnlyPipe,
    [switch] $OnlyKey
)
. "$PSScriptRoot\test-common.ps1"

if ($OnlyPipe) {
    Say 'without admin rights: only the functions of this script'
    $a = Get-Snapshot
    Compare-Snapshot $a (Get-Snapshot)
    $connection = Connect-Alan $OnlyPipe
    Check 'the pipe answers' { (Get-State $connection).power -eq 'off' }
    Check 'errors arrive' { try { [void](Ask $connection leave @{ room = 'x' }); $false } catch { $_ -match 'bad_request' } }
    Say "      a normal user asks for the Alan key: $(Invoke-Unprivileged (Get-KeyTheft $OnlyPipe))"
    Check 'a normal user is imitated' { (Invoke-Unprivileged '([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole("Administrators")') -eq 'False' }
    # Needs a service that was started with this control service: alan-service.exe console <folder> <pipe> http://127.0.0.1:8793
    try {
        Start-Control $connection.State.me.id
        try { [void](Ask $connection on) } catch { Say "      on: $_" }
        Check 'the control service gives it an address' { (Get-State $connection).me.ip -like '10.213.*' } 10
        [void](Ask $connection admin_creators @{ device = $connection.State.me.id; allowed = $true })
        $room = (Ask $connection create_room @{ name = 'home' }).room
        [void](Ask $connection set_site @{ room = $room; name = 'web'; device = $connection.State.me.id; short = $false })
        Check 'a room and a name' { $r = (Get-State $connection).rooms[0]; $r.id -eq $room -and $r.sites[0].full -eq 'web.home.alan' } 5
        try {
            [void](Ask $connection host @{ room = $room; label = 'test'; ports = @(@{ proto = 'tcp'; port = 3979 }, @{ proto = 'udp'; port = 3979 }) })
            $game = ((Get-State $connection).hosting | Where-Object label -eq 'test').id
            [void](Ask $connection unhost @{ game = $game })
        } catch { Say "      host: $_" }
        Check 'without admin rights there is no adapter' { (Get-State $connection).problem.code -eq 'adapter_failed' } 20
    } finally {
        if ($worker) { & taskkill.exe /T /F /PID $worker.Id 2>&1 | Out-Null }
    }
    Close-Alan $connection
    Say "$($failed.Count) failed"
    exit $failed.Count
}

Test-Alan {
    Say '== a planted folder in the place of the state folder'
    Check 'any program can plant it' { (Invoke-Unprivileged "New-Item -ItemType Directory '$state' | Out-Null; Set-Content '$state\planted.txt' 'x'; Test-Path '$state\planted.txt'") -eq 'True' }
    Start-Unprivileged "`$f = [IO.File]::Open('$state\planted.txt', 'Open', 'Read', 'None'); New-Item '$env:TEMP\alan-beside-$PID.ps1.ready' | Out-Null; while (-not (Test-Path '$env:TEMP\alan-beside-$PID.ps1.stop') -and (Get-Date) -lt `$end) { Start-Sleep -Milliseconds 100 }"
    Install-Alan 'the installer, while a program holds that folder,' 2
    Check 'and there is no service' { -not (Get-Service Alan -ErrorAction SilentlyContinue) }
    Stop-Unprivileged

    Say '== install'
    Install-Alan 'the installer'
    Check 'the planted folder was moved aside' { (Test-Path "$state.not-ours-*\planted.txt") -and -not (Test-Path "$state\planted.txt") }
    Check 'the service exists, on demand only, and is not running' { $s = Get-Service Alan; $s.StartType -eq 'Manual' -and $s.Status -eq 'Stopped' }
    Check 'its path is in quotes and in Program Files' { (Get-CimInstance Win32_Service -Filter "Name='Alan'").PathName -eq "`"$program\alan-service.exe`" service" }
    Check 'the test certificate is trusted' { Test-Path "Cert:\LocalMachine\Root\$thumbprint" }
    Check 'alan:// opens the app' { (Get-Item 'HKLM:\SOFTWARE\Classes\alan\shell\open\command').GetValue('') -eq "`"$program\Alan.exe`" `"%1`"" }
    Check 'the state folder is for SYSTEM and administrators only' {
        $acl = Get-Acl $state
        $who = @($acl.Access | ForEach-Object { $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value } | Sort-Object -Unique)
        $acl.AreAccessRulesProtected -and ($who -join ' ') -eq 'S-1-5-18 S-1-5-32-544'
    }
    Check 'the driver file is signed' { (Get-AuthenticodeSignature "$program\wintun.dll").Status -eq 'Valid' }

    # The test's Alan key, as the owner would place his: an administrator puts the plain file there.
    New-Item -ItemType Directory "$state\$sid" | Out-Null
    [IO.File]::WriteAllText("$state\$sid\alan.key", '02' * 32)

    Say '== a user without admin rights'
    Check 'may not stop, change or delete the service' {
        $r = Invoke-Unprivileged 'foreach ($a in @("stop","Alan"),@("config","Alan","start=","auto"),@("delete","Alan"),@("sdset","Alan","D:(A;;GA;;;WD)")) { & sc.exe @a | Out-Null; $LASTEXITCODE }'
        $r -eq '5 5 5 5'
    }
    Check 'cannot read the state' { (Invoke-Unprivileged "try { Get-ChildItem '$state' -ErrorAction Stop; 'open' } catch { 'closed' }") -eq 'closed' }
    Check 'cannot write to the program folder' { (Invoke-Unprivileged "try { [IO.File]::WriteAllText('$program\x', 'x'); 'open' } catch { 'closed' }") -eq 'closed' }
    Check 'may start the service' { (Invoke-Unprivileged '& sc.exe start Alan | Out-Null; $LASTEXITCODE') -eq '0' }
    Check 'may use the pipe' {
        (Invoke-Unprivileged '$p = New-Object IO.Pipes.NamedPipeClientStream ".", "alan", ([IO.Pipes.PipeAccessRights]::ReadWrite), "None", "Identification", "None"; $p.Connect(8000); $p.IsConnected') -eq 'True'
    }
    Check 'but not answer in the place of the service' {
        (Invoke-Unprivileged '$p = New-Object IO.Pipes.NamedPipeClientStream ".", "alan", ([IO.Pipes.PipeAccessRights]::ReadWrite), "None", "Identification", "None"; $p.Connect(8000); try { New-Object IO.Pipes.NamedPipeServerStream "alan", "InOut", -1 | Out-Null; "open" } catch { "closed" }') -eq 'closed'
    }
    Check 'the service ends when nobody is connected' { (Get-Service Alan).Status -eq 'Stopped' } 30

    # It has just ended, so it is started first.
    Check 'may not use the Alan key' { $script:answer = Invoke-Unprivileged ('& sc.exe start Alan | Out-Null; ' + (Get-KeyTheft 'alan')); $answer -eq 'needs_admin' }
    Say "      the answer: $answer"
    Check 'the service has ended again' { (Get-Service Alan).Status -eq 'Stopped' } 30
    if ($OnlyKey) { return }

    Say '== on'
    $alan = Connect-Alan
    $me = $alan.State.me.id
    Check 'it has an identity' { $me -match '^[0-9a-f]{64}$' }
    Check 'the pipe belongs to the administrators' { $alan.Stream.GetAccessControl().GetOwner([Security.Principal.SecurityIdentifier]).Value -eq 'S-1-5-32-544' }
    Check 'the Alan key was taken over, and encrypted' { $alan.Hello.admin -and [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$state\$sid\alan.key"), 0, 5) -eq 'dpapi' }
    Start-Control $me
    Switch-On $alan
    $ip = $last.me.ip
    Check 'the adapter has the address' { (Get-NetIPAddress -InterfaceAlias alan -AddressFamily IPv4).IPAddress -eq $ip } 5
    Check 'the name rule is set' { @(Get-Rules) -contains $ourRule }
    Check 'never-open ports are blocked on our adapter only' {
        $rules = @(Get-NetFirewallRule -Group Alan)
        $rules.Count -eq 2 -and -not ($rules | Where-Object { $_.Action -ne 'Block' -or ($_ | Get-NetFirewallInterfaceFilter).InterfaceAlias -ne 'alan' })
    }
    [void](Ask $alan admin_creators @{ device = $me; allowed = $true })
    $room = (Ask $alan create_room @{ name = 'home' }).room
    [void](Ask $alan set_site @{ room = $room; name = 'web'; device = $me; short = $false })
    Check 'Windows finds web.home.alan' { @(Resolve-DnsName web.home.alan -Type A -DnsOnly).IPAddress -contains $ip } 10
    Check 'so do programs' { [Net.Dns]::GetHostAddresses('web.home.alan')[0].ToString() -eq $ip } 5
    Check 'an unknown name is refused' { -not (Resolve-DnsName nothing.home.alan -Type A -DnsOnly -ErrorAction SilentlyContinue) }
    Check 'other names still work' { @(Resolve-DnsName example.com -Type A -DnsOnly).Count -gt 0 } 5
    Check 'Tailscale works as before' { (Test-Tailscale) -eq $before['Tailscale'][0] } 10

    [void](Ask $alan host @{ room = $room; label = 'test'; ports = @(@{ proto = 'tcp'; port = 3979 }, @{ proto = 'udp'; port = 3979 }) })
    Check 'a hosted game gets its two permissions' {
        $rules = @(Get-NetFirewallRule -Group Alan -Action Allow)
        $wrong = $rules | Where-Object {
            $port = $_ | Get-NetFirewallPortFilter
            $port.LocalPort -ne '3979' -or ($_ | Get-NetFirewallAddressFilter).RemoteAddress -notmatch '^10\.213\.0\.0/' -or
            ($_ | Get-NetFirewallInterfaceFilter).InterfaceAlias -ne 'alan'
        }
        $rules.Count -eq 2 -and -not $wrong
    } 5
    $game = ((Get-State $alan).hosting | Where-Object label -eq 'test').id
    [void](Ask $alan unhost @{ game = $game })
    Check 'and loses them' { -not (Get-NetFirewallRule -Group Alan -Action Allow -ErrorAction SilentlyContinue) } 5

    Say '== off'
    [void](Ask $alan off)
    Check-Clean 'after off' 10
    Close-Alan $alan
    Check 'the service ends by itself' { (Get-Service Alan).Status -eq 'Stopped' } 25

    Say '== the window closes while on'
    $alan = Connect-Alan
    Check 'same identity after a restart, and the room is there' { $alan.State.me.id -eq $me -and $alan.State.rooms[0].id -eq $room }
    Switch-On $alan
    Close-Alan $alan
    Check-Clean 'after the window closed' 10

    Say '== killed while on'
    $alan = Connect-Alan
    Switch-On $alan
    [void](Ask $alan host @{ room = $room; label = 'test'; ports = @(@{ proto = 'tcp'; port = 3979 }) })
    $process = (Get-CimInstance Win32_Service -Filter "Name='Alan'").ProcessId
    Stop-Process -Id $process -Force
    Close-Alan $alan
    # Windows starts it once more, it cleans up and ends.
    Check-Clean 'after the kill' 20
    Check 'the service ends again' { (Get-Service Alan).Status -eq 'Stopped' } 30
    $alan = Connect-Alan
    Check 'same identity after the kill' { $alan.State.me.id -eq $me }

    Say '== a new version over a running one'
    Switch-On $alan
    Install-Alan 'the installer'
    Close-Alan $alan
    Check-Clean 'after the installation' 10
    $alan = Connect-Alan
    Check 'same identity after the installation' { $alan.State.me.id -eq $me }
    Close-Alan $alan

    Say '== a new version while somebody keeps starting the service'
    Check 'the service ends before that' { (Get-Service Alan).Status -eq 'Stopped' } 30
    $new = Get-Sums
    Set-OldProgram
    Check 'the installed program counts as old' { (Get-Sums) -ne $new }
    Start-Unprivileged "New-Item '$env:TEMP\alan-beside-$PID.ps1.ready' | Out-Null; while (-not (Test-Path '$env:TEMP\alan-beside-$PID.ps1.stop') -and (Get-Date) -lt `$end) { & sc.exe start Alan | Out-Null }"
    Check 'somebody starts it' { (Get-Service Alan).Status -eq 'Running' } 10
    Install-Alan 'the installer'
    Stop-Unprivileged
    Check 'all files are the new ones' { (Get-Sums) -eq $new }
    Check 'the service can be started' { (Get-Service Alan).StartType -eq 'Manual' }

    Say '== a new version while somebody holds a file'
    Check 'the service ends before that, too' { (Get-Service Alan).Status -eq 'Stopped' } 30
    Set-OldProgram
    $old = Get-Sums
    Start-Unprivileged "`$f = [IO.File]::Open('$program\wintun.dll', 'Open', 'Read', 'None'); New-Item '$env:TEMP\alan-beside-$PID.ps1.ready' | Out-Null; while (-not (Test-Path '$env:TEMP\alan-beside-$PID.ps1.stop') -and (Get-Date) -lt `$end) { Start-Sleep -Milliseconds 100 }"
    Install-Alan 'the installer' 2
    Stop-Unprivileged
    Check 'the older version is untouched and can be used' { (Get-Sums) -eq $old -and (Get-Service Alan).StartType -eq 'Manual' }
    Install-Alan 'the installer after that'
    Check 'now all files are the new ones' { (Get-Sums) -eq $new }

    Say '== uninstall'
    Uninstall-Alan ''
    Check 'the identity is kept' { Test-Path "$state\$sid\device.key" }
    Check 'the certificate is gone' { -not (Test-Path "Cert:\LocalMachine\Root\$thumbprint") }
    Install-Alan 'installing again'
    $alan = Connect-Alan
    Check 'the kept identity is used' { $alan.State.me.id -eq $me }
    Close-Alan $alan
    # A junction in the place of the window's cache, as any program could plant it.
    $victim = "$env:TEMP\alan-victim-$PID"
    New-Item -ItemType Directory $victim | Out-Null
    Set-Content "$victim\canary.txt" 'x'
    if (Test-Path $cache) { Move-Item $cache "$cache.test-$PID" }
    Check 'any program can plant a junction' { (Invoke-Unprivileged "New-Item -ItemType Junction '$cache' -Target '$victim' | Out-Null; Test-Path '$cache\canary.txt'") -eq 'True' }
    Uninstall-Alan '/DELETEAPPDATA'
    Check 'what the junction leads to is still there' { Test-Path "$victim\canary.txt" }
    Check 'the identity is deleted when asked for' { -not (Test-Path $state) }
}
