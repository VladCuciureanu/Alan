# What test-admin.ps1 and test-trial.ps1 share. They load it after their parameters: $Installer, $TestRoot, $Port, $Log.
$ErrorActionPreference = 'Stop'
$program = Join-Path $env:ProgramFiles 'Alan'
$state = Join-Path $env:ProgramData 'Alan'
$cache = Join-Path $env:LOCALAPPDATA 'alan.app'
$nrpt = 'HKLM:\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig',
    'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig'
$ourRule = '{6c4b9a1e-4d0b-4c7c-9b57-a1a9213e0053}'
$firewall = 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules'
$repo = Split-Path $PSScriptRoot
$worker = $null
# What a test adds to the cleaning up.
$alsoRemove = $null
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
        'trusted roots' = @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\CurrentUser\Root | ForEach-Object { "$($_.PSParentPath) $($_.Thumbprint)" })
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

function Connect-Alan([string] $pipe = 'alan') {
    $end = (Get-Date).AddSeconds(20)
    while ($true) {
        if ($pipe -eq 'alan' -and (Get-Service Alan).Status -eq 'Stopped') { Start-Service Alan }
        $stream = New-Object System.IO.Pipes.NamedPipeClientStream '.', $pipe, 'InOut', 'Asynchronous', 'Identification'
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

# What a program would do that wants the Alan key to sign something.
function Get-KeyTheft([string] $pipe) {
    '$p = New-Object IO.Pipes.NamedPipeClientStream ".", "' + $pipe + '", ([IO.Pipes.PipeAccessRights]::ReadWrite), "None", "Identification", "None"; $p.Connect(8000); $w = New-Object IO.StreamWriter $p; $w.WriteLine((@{ id = 1; do = "admin_ban"; device = "22" * 32; banned = $true } | ConvertTo-Json -Compress)); $w.Flush(); ((New-Object IO.StreamReader $p).ReadLine() | ConvertFrom-Json).error'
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

function Start-Control([string] $device) {
    $key = '8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394'
    $script:worker = Start-Process node "`"$repo\harness\worker.mjs`" $Port $key $device" -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput "$Log.control" -RedirectStandardError "$Log.control-errors"
    Check 'the control service runs' { (Invoke-RestMethod "http://127.0.0.1:$Port/v1/health" -TimeoutSec 2).ok } 60
}

function Remove-Everything {
    foreach ($connection in @($connections)) { $connection.Stream.Dispose() }
    Stop-Unprivileged
    # Only the junction itself.
    if ((Get-Item $cache -ErrorAction SilentlyContinue).LinkType) { [IO.Directory]::Delete($cache) }
    if (Test-Path "$cache.test-$PID") { Move-Item "$cache.test-$PID" $cache }
    Remove-Item "$env:TEMP\alan-victim-$PID" -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item "$state.not-ours-*" -Recurse -Force
    if ($alsoRemove) { & $alsoRemove }
    if ($worker) { & taskkill.exe /T /F /PID $worker.Id 2>&1 | Out-Null }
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
    if ($thumbprint -and (Test-Path "Cert:\LocalMachine\Root\$thumbprint")) {
        Say 'cleaning up: the certificate'
        Remove-Item "Cert:\LocalMachine\Root\$thumbprint"
    }
    foreach ($place in $program, $state, 'HKLM:\SOFTWARE\Classes\alan', 'HKLM:\SOFTWARE\Alan', 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Alan') {
        if (Test-Path -LiteralPath $place) { Say "cleaning up: $place"; Remove-Item -LiteralPath $place -Recurse -Force }
    }
    Remove-Item "$repo\harness\run\worker-$Port" -Recurse -Force -ErrorAction SilentlyContinue
}

# Runs the steps on a PC that has nothing of Alan, and afterwards removes everything and compares. Ends the script.
function Test-Alan([scriptblock] $steps) {
    $principal = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'This needs a PowerShell with admin rights.' }
    $script:Installer = (Resolve-Path -LiteralPath $Installer).Path
    $script:thumbprint = $null
    $rootFile = New-Object Security.Cryptography.X509Certificates.X509Certificate2 (Resolve-Path -LiteralPath $TestRoot).Path
    $present = @($program, $state, 'HKLM:\SOFTWARE\Classes\alan', 'HKLM:\SOFTWARE\Alan', "Cert:\LocalMachine\Root\$($rootFile.Thumbprint)") | Where-Object { Test-Path -LiteralPath $_ }
    if ($present -or (Test-Path "$state.not-ours-*") -or (Get-Service Alan -ErrorAction SilentlyContinue) -or (Get-OurFirewallRules).Count -or (Get-Adapter)) {
        throw "Something of Alan is on this PC already, so nothing was changed: $present"
    }
    $script:thumbprint = $rootFile.Thumbprint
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
