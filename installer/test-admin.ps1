<#
Installs Alan in a virtual machine, tries it, removes it, and shows that Windows is as it was before.

    1. On the PC, in the root of the repository: installer\trial\prepare.ps1 -Installer <file>
    2. Copy target\admin-test into the VM (installer\outside makes one). There, in a PowerShell with admin rights, signed in as
       the same user, in that folder:
       powershell -ExecutionPolicy Bypass -File test-admin.ps1

It asks nothing, does not restart Windows, and takes about eight minutes. It stops at once if an Alan is already installed.
Alan accepts only front desks with https, so the VM runs one with a certificate that it makes and trusts for this test
(trial\desk.mjs). Therefore it refuses to run on a real PC.
#>
param(
    [string] $Installer = (Get-ChildItem "$PSScriptRoot\Alan_*_x64-setup.exe" | Select-Object -Last 1).FullName,
    [string] $Log = (Join-Path $PSScriptRoot ("test-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date)))
)
$ErrorActionPreference = 'Stop'
$program = Join-Path $env:ProgramFiles 'Alan'
$state = Join-Path $env:ProgramData 'Alan'
$cache = Join-Path $env:LOCALAPPDATA 'alan.app'
$nrpt = 'HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig',
    'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig'
$ourRule = '{6c4b9a1e-4d0b-4c7c-9b57-a1a9213e0053}'
$firewall = 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules'
$desk = $null
$deskAddress = '25.0.0.99'
$deskName = 'desk.alan-trial.example'
$hosts = "$env:SystemRoot\System32\drivers\etc\hosts"
$connections = New-Object System.Collections.ArrayList
$failed = New-Object System.Collections.ArrayList

function Say([string] $text) {
    $line = '{0:HH:mm:ss}  {1}' -f (Get-Date), $text
    Write-Host $line
    Add-Content -LiteralPath $Log -Value $line -Encoding UTF8
}

function Check([string] $what, [scriptblock] $condition, [int] $seconds = 0) {
    $start = Get-Date
    do {
        $why = ''
        try { $good = [bool](& $condition) } catch { $good = $false; $why = " ($($_.Exception.Message))" }
        if ($good) { break }
        Start-Sleep -Milliseconds 300
    } while (((Get-Date) - $start).TotalSeconds -lt $seconds)
    $took = if ($seconds) { ', {0:n1} s' -f ((Get-Date) - $start).TotalSeconds }
    if ($good) { Say "PASS  $what$took" } else { Say "FAIL  $what$took$why"; [void]$failed.Add($what) }
}

# --- What this PC looks like

function Get-Rules { foreach ($table in $nrpt) { Get-ChildItem $table -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName } } }

function Get-FirewallRules {
    $key = Get-Item $firewall
    foreach ($name in $key.GetValueNames()) { "$name = $($key.GetValue($name))" }
}

function Get-OurFirewallRules { @(Get-FirewallRules | Where-Object { $_ -like '*|EmbedCtxt=Alan|*' }) }

# Those of the PC itself, see service\src\authority.rs.
function Get-OurRoots { @(Get-ChildItem Cert:\LocalMachine\Root | Where-Object Subject -match '(^|, )O=Alan(,|$)') }

function Test-Tailscale {
    if (-not (Get-Service Tailscale -ErrorAction SilentlyContinue)) { return 'not installed' }
    try {
        $status = & tailscale status --json 2>$null | Out-String | ConvertFrom-Json
        $name = $status.Self.DNSName.TrimEnd('.')
        $found = @(Resolve-DnsName $name -Type A -DnsOnly -ErrorAction SilentlyContinue).Count -gt 0
        "$($status.BackendState), its names work: $found"
    } catch { 'no answer' }
}

function Get-Snapshot {
    $shortcuts = [Environment]::GetFolderPath('CommonDesktopDirectory'), [Environment]::GetFolderPath('CommonPrograms'),
        [Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs')
    $places = @($program, $state, 'HKLM:\SOFTWARE\Classes\alan', 'HKLM:\SOFTWARE\Alan', 'HKCU:\SOFTWARE\Alan',
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Alan') + ($shortcuts | ForEach-Object { "$_\Alan.lnk" })
    [ordered]@{
        'network adapters' = @(Get-NetAdapter -IncludeHidden | ForEach-Object { "$($_.Name) | $($_.InterfaceDescription)" })
        'addresses' = @(Get-NetIPAddress -AddressFamily IPv4 | ForEach-Object { "$($_.InterfaceAlias) $($_.IPAddress)/$($_.PrefixLength)" })
        'routes' = @(Get-NetRoute -AddressFamily IPv4 | ForEach-Object { "$($_.InterfaceAlias) $($_.DestinationPrefix) $($_.NextHop) $($_.RouteMetric)" })
        'name rules' = @(foreach ($table in $nrpt) {
                Get-ChildItem $table -ErrorAction SilentlyContinue | ForEach-Object {
                    $rule = $_
                    foreach ($value in $rule.GetValueNames()) { "$($rule.Name) $value = $($rule.GetValue($value) -join ' ')" }
                } })
        'firewall rules' = @(Get-FirewallRules)
        # Windows itself switches BITS between manual and automatic several times a day.
        'services' = @(Get-Service | ForEach-Object { if ($_.Name -eq 'BITS') { 'BITS' } else { "$($_.Name) $($_.StartType)" } })
        'drivers' = @(Get-CimInstance Win32_SystemDriver | ForEach-Object { $_.Name })
        # Not those of Microsoft's own list (AuthRoot): Windows fetches them when a program's signature needs one.
        'trusted roots' = @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\CurrentUser\Root | Where-Object { -not (Test-Path "Cert:\LocalMachine\AuthRoot\$($_.Thumbprint)") } | ForEach-Object { "$($_.PSParentPath) $($_.Thumbprint)" })
        'files and registry of Alan' = @($places | Where-Object { Test-Path -LiteralPath $_ }) + @(Get-Item "$state.not-ours-*", "$cache*" | ForEach-Object { $_.FullName })
        'Tailscale' = @(Test-Tailscale)
    }
}

function Compare-Snapshot($before, $after) {
    foreach ($part in $before.Keys) {
        $lost = @($before[$part] | Where-Object { $after[$part] -notcontains $_ })
        $new = @($after[$part] | Where-Object { $before[$part] -notcontains $_ })
        Check "as before: $part ($(@($before[$part]).Count))" { -not $lost -and -not $new }
        $lost | Select-Object -First 10 | ForEach-Object { Say "      gone: $_" }
        $new | Select-Object -First 10 | ForEach-Object { Say "      new:  $_" }
    }
}

# --- The service's pipe

function Connect-Alan {
    $end = (Get-Date).AddSeconds(20)
    while ($true) {
        if ((Get-Service Alan).Status -eq 'Stopped') { Start-Service Alan }
        $stream = New-Object System.IO.Pipes.NamedPipeClientStream '.', 'alan', 'InOut', 'Asynchronous', 'Identification'
        try { $stream.Connect(1000); break } catch { $stream.Dispose(); if ((Get-Date) -gt $end) { throw } }
        Start-Sleep -Milliseconds 200
    }
    $utf8 = New-Object System.Text.UTF8Encoding $false
    $connection = [pscustomobject]@{
        Stream = $stream; Reader = New-Object System.IO.StreamReader $stream, $utf8
        Writer = New-Object System.IO.StreamWriter $stream, $utf8; Reading = $null; Id = 0; State = $null
    }
    $connection.Writer.NewLine = "`n"
    $connection.Writer.AutoFlush = $true
    [void]$connections.Add($connection)
    $hello = Ask $connection hello @{ protocol = 2 }
    $connection.State = $hello.state
    $connection | Add-Member Hello $hello
    $connection
}

function Read-Message($connection, [int] $milliseconds) {
    if (-not $connection.Reading) { $connection.Reading = $connection.Reader.ReadLineAsync() }
    if (-not $connection.Reading.Wait($milliseconds)) { return $null }
    $line = $connection.Reading.Result
    $connection.Reading = $null
    if ($null -eq $line) { throw 'the service closed the connection' }
    $message = $line | ConvertFrom-Json
    if ($message.event -eq 'state') { $connection.State = $message }
    $message
}

function Ask($connection, [string] $do, [hashtable] $fields = @{}) {
    $connection.Id++
    $connection.Writer.WriteLine((@{ id = $connection.Id; do = $do } + $fields | ConvertTo-Json -Compress -Depth 5))
    $end = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $end) {
        $message = Read-Message $connection 500
        if ($message -and $message.id -eq $connection.Id) {
            if (-not $message.ok) { throw "${do}: $($message.error): $($message.message)" }
            return $message
        }
    }
    throw "${do}: no answer"
}

# The newest state, after everything that has arrived.
function Get-State($connection) { while (Read-Message $connection 50) { }; $connection.State }

function Close-Alan($connection) { $connection.Stream.Dispose(); $connections.Remove($connection) }

function Switch-On($connection) {
    [void](Ask $connection on)
    Check 'switched on' { $script:last = Get-State $connection; $last.power -eq 'on' } 40
    if ($last.problem) { Say "      problem: $($last.problem.code): $($last.problem.message)" }
}

function Get-Adapter { Get-NetAdapter -Name alan -ErrorAction SilentlyContinue }

function Check-Clean([string] $when, [int] $seconds) {
    Check "${when}: no adapter" { -not (Get-Adapter) } $seconds
    Check "${when}: no route to 10.213.0.0/16" { -not (Get-NetRoute | Where-Object DestinationPrefix -like '10.213.*') } $seconds
    Check "${when}: no name rule" { @(Get-Rules) -notcontains $ourRule } $seconds
    Check "${when}: no firewall rule" { (Get-OurFirewallRules).Count -eq 0 } $seconds
}

# --- As a user without admin rights

function Invoke-Unprivileged([string] $script) {
    $folder = Join-Path $env:TEMP "alan-user-$PID"
    New-Item -ItemType Directory -Force $folder | Out-Null
    $out = Join-Path $folder 'out.txt'
    Remove-Item $out -ErrorAction SilentlyContinue
    $file = Join-Path $folder 'part.ps1'
    Set-Content $file "`$r = & { $script }; Set-Content '$out.new' ([string]`$r); Move-Item '$out.new' '$out'" -Encoding UTF8
    $command = "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$file`""
    & runas.exe /machine:amd64 /trustlevel:0x20000 $command | Out-Null
    $end = (Get-Date).AddSeconds(25)
    while (-not (Test-Path $out) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 200 }
    $result = if (Test-Path $out) { "$(Get-Content $out -Raw)".Trim() } else { 'did not run' }
    Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
    $result
}

# What a program would do that wants the owner's key to sign something.
function Get-KeyTheft([string] $desk) {
    '$p = New-Object IO.Pipes.NamedPipeClientStream ".", "alan", ([IO.Pipes.PipeAccessRights]::ReadWrite), "None", "Identification", "None"; $p.Connect(8000); $w = New-Object IO.StreamWriter $p; $w.WriteLine((@{ id = 1; do = "admin_ban"; desk = "' + $desk + '"; device = "22" * 32; banned = $true } | ConvertTo-Json -Compress)); $w.Flush(); ((New-Object IO.StreamReader $p).ReadLine() | ConvertFrom-Json).error'
}

# Goes on beside this script until the file $stop appears.
function Start-Unprivileged([string] $script) {
    $file = Join-Path $env:TEMP "alan-beside-$PID.ps1"
    $script:stop = "$file.stop"
    $script:ready = "$file.ready"
    Remove-Item $stop, $ready -ErrorAction SilentlyContinue
    Set-Content $file "`$end = (Get-Date).AddSeconds(120); $script" -Encoding UTF8
    & runas.exe /machine:amd64 /trustlevel:0x20000 "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$file`"" | Out-Null
    $end = (Get-Date).AddSeconds(20)
    while (-not (Test-Path $ready) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 100 }
    if (-not (Test-Path $ready)) { throw 'the program beside this one did not start' }
}

function Stop-Unprivileged {
    if (-not $stop) { return }
    New-Item $stop -Force | Out-Null
    Start-Sleep -Seconds 2
    Remove-Item (Join-Path $env:TEMP "alan-beside-$PID.ps1*") -Force -ErrorAction SilentlyContinue
}

# --- Steps

function Install-Alan([string] $what, [int] $code = 0) {
    $run = Start-Process $Installer '/S' -PassThru -Wait
    Check "$what ends with $code" { $run.ExitCode -eq $code }
}

function Get-Sums { @(Get-ChildItem $program -File | Where-Object Name -ne 'uninstall.exe' | ForEach-Object { "$($_.Name) $((Get-FileHash $_.FullName).Hash)" }) -join ' ' }

# So that a file that was not replaced can be told from a new one. The program does not mind.
function Set-OldProgram {
    $file = [IO.File]::Open("$program\alan-service.exe", 'Append')
    $file.WriteByte(0)
    $file.Close()
}

function Uninstall-Alan([string] $options) {
    Start-Process "$program\uninstall.exe" "/S $options" -Wait
    # It goes on from a copy of itself.
    Check "uninstalled $options" { -not (Test-Path $program) -and -not (Get-Service Alan -ErrorAction SilentlyContinue) } 60
}

# --- A front desk in this VM, on an address that only it has

function Start-Desk {
    $rsa = [Security.Cryptography.RSA]::Create(2048)
    $request = New-Object Security.Cryptography.X509Certificates.CertificateRequest (
        'CN=Alan test desk', $rsa, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $names = New-Object Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder
    $names.AddDnsName($deskName)
    $request.CertificateExtensions.Add($names.Build())
    $made = $request.CreateSelfSigned([DateTimeOffset]::Now.AddDays(-1), [DateTimeOffset]::Now.AddDays(2))
    [IO.File]::WriteAllBytes("$PSScriptRoot\desk.pfx", $made.Export('Pfx', 'trial'))
    Use-DeskRoot { param($roots) $roots.Add((New-Object Security.Cryptography.X509Certificates.X509Certificate2 (, $made.RawData))) }
    New-NetIPAddress -InterfaceAlias 'Loopback Pseudo-Interface 1' -IPAddress $deskAddress -PrefixLength 32 -SkipAsSource $true | Out-Null
    Set-Hosts "$deskAddress $deskName # alan-trial"
    $script:desk = Start-Process "$PSScriptRoot\node.exe" "`"$PSScriptRoot\trial\desk.mjs`" $deskAddress https://$deskName" -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput "$Log.desk" -RedirectStandardError "$Log.desk-errors"
    $link = "$PSScriptRoot\tests\run\front-desk-8787\setup-link"
    Check 'the front desk runs' { [Net.ServicePointManager]::SecurityProtocol = 'Tls12'; (Test-Path $link) -and (Invoke-RestMethod "https://$deskName/v1/desk" -TimeoutSec 5).desk } 90
    [IO.File]::ReadAllText($link).Trim()
}

function Use-DeskRoot([scriptblock] $work) {
    $roots = New-Object Security.Cryptography.X509Certificates.X509Store 'Root', 'LocalMachine'
    $roots.Open('ReadWrite')
    try { & $work $roots } finally { $roots.Close() }
}

# Windows reads the file after each change, so it is in use for moments.
function Set-Hosts([string[]] $lines = @()) {
    foreach ($try in 1..50) {
        try {
            $kept = @([IO.File]::ReadAllLines($hosts) | Where-Object { $_ -notlike '*# alan-trial' })
            [IO.File]::WriteAllLines($hosts, [string[]]($kept + $lines))
            return
        } catch { if ($try -eq 50) { throw } }
        Start-Sleep -Milliseconds 200
    }
}

function Stop-Desk {
    if ($desk) { & taskkill.exe /T /F /PID $desk.Id 2>&1 | Out-Null }
    Use-DeskRoot { param($roots) @($roots.Certificates | Where-Object Subject -eq 'CN=Alan test desk') | ForEach-Object { $roots.Remove($_) } }
    Remove-NetIPAddress -IPAddress $deskAddress -Confirm:$false -ErrorAction SilentlyContinue
    Set-Hosts
    Remove-Item "$PSScriptRoot\desk.pfx" -ErrorAction SilentlyContinue
}

function Remove-Everything {
    foreach ($connection in @($connections)) { $connection.Stream.Dispose() }
    Stop-Unprivileged
    # Only the junction itself.
    if ((Get-Item $cache -ErrorAction SilentlyContinue).LinkType) { [IO.Directory]::Delete($cache) }
    if (Test-Path "$cache.test-$PID") { Move-Item "$cache.test-$PID" $cache }
    Remove-Item "$env:TEMP\alan-victim-$PID" -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item "$state.not-ours-*" -Recurse -Force
    Stop-Desk
    if (Test-Path "$program\uninstall.exe") {
        Start-Process "$program\uninstall.exe" '/S /DELETEAPPDATA' -Wait
        $end = (Get-Date).AddSeconds(60)
        while ((Test-Path $program) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 500 }
    }
    # What a broken uninstaller would leave. All of it was checked to be absent before the test.
    $service = Get-CimInstance Win32_Service -Filter "Name='Alan'"
    if ($service) {
        Say 'cleaning up: the service'
        if ($service.ProcessId) { Stop-Process -Id $service.ProcessId -Force -ErrorAction SilentlyContinue }
        & sc.exe delete Alan | Out-Null
    }
    foreach ($table in $nrpt) {
        if (Test-Path "$table\$ourRule") { Say 'cleaning up: the name rule'; Remove-Item "$table\$ourRule" -Recurse -Force }
    }
    if ((Get-OurFirewallRules).Count) { Say 'cleaning up: firewall rules'; Get-NetFirewallRule -Group Alan | Remove-NetFirewallRule }
    foreach ($root in Get-OurRoots) { Say 'cleaning up: a certificate'; Remove-Item $root.PSPath }
    foreach ($place in $program, $state, 'HKLM:\SOFTWARE\Classes\alan', 'HKLM:\SOFTWARE\Alan', 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Alan') {
        if (Test-Path -LiteralPath $place) { Say "cleaning up: $place"; Remove-Item -LiteralPath $place -Recurse -Force }
    }
    Remove-Item "$PSScriptRoot\tests\run" -Recurse -Force -ErrorAction SilentlyContinue
}

# Runs the steps on a PC that has nothing of Alan, and afterwards removes everything and compares. Ends the script.
function Test-Alan([scriptblock] $steps) {
    $principal = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'This needs a PowerShell with admin rights.' }
    $pc = Get-CimInstance Win32_ComputerSystem
    if ("$($pc.Manufacturer) $($pc.Model)" -notmatch 'Virtual|VMware|QEMU|Xen') {
        throw 'This is no virtual machine. No real PC should trust a certificate that was made for a test'
    }
    $script:Installer = (Resolve-Path -LiteralPath $Installer).Path
    $present = @($program, $state, 'HKLM:\SOFTWARE\Classes\alan', 'HKLM:\SOFTWARE\Alan') | Where-Object { Test-Path -LiteralPath $_ }
    if ($present -or (Test-Path "$state.not-ours-*") -or (Get-Service Alan -ErrorAction SilentlyContinue) -or (Get-OurFirewallRules).Count -or (Get-OurRoots).Count -or (Get-Adapter)) {
        throw "Something of Alan is on this PC already, so nothing was changed: $present"
    }
    $script:sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value

    Say "log: $Log"
    Say 'looking at this PC'
    $script:before = Get-Snapshot
    Say "Tailscale: $($before['Tailscale'])"
    try {
        . $steps
    } catch {
        Say "FAIL  the test broke off: $($_.Exception.Message) at line $($_.InvocationInfo.ScriptLineNumber)"
        [void]$failed.Add('the test ran to its end')
        if (Test-Path "$state\service.log") { Get-Content "$state\service.log" -Tail 30 | ForEach-Object { Say "      $_" } }
    } finally {
        Say '== clean up and compare'
        try { Remove-Everything } catch { Say "FAIL  cleaning up: $($_.Exception.Message)"; [void]$failed.Add('cleaning up') }
        Start-Sleep -Seconds 3
        Compare-Snapshot $before (Get-Snapshot)
        Say 'Not compared: Windows remembers the network "alan" in its list of networks, and keeps the wintun driver package, which Tailscale shares.'
        Say "$($failed.Count) failed"
        $failed | ForEach-Object { Say "      $_" }
    }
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
    Check 'this PC trusts a certificate of its own' { (Get-OurRoots).Count -eq 1 -and (Test-Path "$state\authority.crt") }
    $root = (Get-OurRoots).Thumbprint
    Check 'whose key is encrypted' { $key = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$state\authority.key")); $key.Length -gt 200 -and $key -notmatch 'PRIVATE KEY' }
    Check 'alan:// opens the app' { (Get-Item 'HKLM:\SOFTWARE\Classes\alan\shell\open\command').GetValue('') -eq "`"$program\Alan.exe`" `"%1`"" }
    Check 'the state folder is for SYSTEM and administrators only' {
        $acl = Get-Acl $state
        $who = @($acl.Access | ForEach-Object { $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value } | Sort-Object -Unique)
        $acl.AreAccessRulesProtected -and ($who -join ' ') -eq 'S-1-5-18 S-1-5-32-544'
    }
    Check 'the driver file is signed' { (Get-AuthenticodeSignature "$program\wintun.dll").Status -eq 'Valid' }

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

    Say '== on'
    $alan = Connect-Alan
    $me = $alan.State.me.id
    Check 'it has an identity' { $me -match '^[0-9a-f]{64}$' }
    Check "the service, as SYSTEM, goes on with the installer's certificate" { (Get-OurRoots).Thumbprint -eq $root }
    Check 'the pipe belongs to the administrators' { $alan.Stream.GetAccessControl().GetOwner([Security.Principal.SecurityIdentifier]).Value -eq 'S-1-5-32-544' }
    $added = Ask $alan add_desk @{ code = Start-Desk }
    Check 'it becomes the owner of the front desk' { $added.desk -and $added.backup }
    Check "a program without admin rights may not use the owner's key" { $script:answer = Invoke-Unprivileged (Get-KeyTheft $added.desk); $answer -eq 'needs_admin' }
    Say "      the answer: $answer"
    Switch-On $alan
    $ip = $last.me.ip
    Check 'the adapter has the address' { (Get-NetIPAddress -InterfaceAlias alan -AddressFamily IPv4).IPAddress -eq $ip } 5
    Check 'the name rule is set' { @(Get-Rules) -contains $ourRule }
    Check 'never-open ports are blocked on our adapter only' {
        $rules = @(Get-NetFirewallRule -Group Alan)
        $rules.Count -eq 2 -and -not ($rules | Where-Object { $_.Action -ne 'Block' -or ($_ | Get-NetFirewallInterfaceFilter).InterfaceAlias -ne 'alan' })
    }
    $room = (Ask $alan create_room @{ name = 'home' }).room
    [void](Ask $alan set_site @{ room = $room; name = 'web'; device = $me })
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
    Check 'and the same certificate' { (Get-OurRoots).Thumbprint -eq $root }
    Close-Alan $alan

    Say '== somebody removes the certificate'
    Check 'the service ends' { (Get-Service Alan).Status -eq 'Stopped' } 30
    Get-OurRoots | ForEach-Object { Remove-Item $_.PSPath }
    Close-Alan (Connect-Alan)
    Check 'the service puts it back' { (Get-OurRoots).Thumbprint -eq $root }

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
    Check 'the certificate and its key are gone' { (Get-OurRoots).Count -eq 0 -and -not (Test-Path "$state\authority.*") }
    Install-Alan 'installing again'
    $alan = Connect-Alan
    Check 'the kept identity is used, with a new certificate' { $alan.State.me.id -eq $me -and (Get-OurRoots).Count -eq 1 -and (Get-OurRoots).Thumbprint -ne $root }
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
