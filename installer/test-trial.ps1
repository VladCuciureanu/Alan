<#
Installs Alan on this PC and tries it with a second machine, which is a container; then removes everything and shows
that Windows is as it was before. LAN games in both directions, https in Edge and Chrome, an own relay, and speed.

    1. As yourself, in the root of the repository: installer\trial\prepare.ps1
    2. In a PowerShell with admin rights, signed in as the same user, with Docker running, in the same folder:
       powershell -ExecutionPolicy Bypass -File target\trial-run\installer\test-trial.ps1

It asks nothing, does not restart Windows, and takes about three minutes. It stops at once if an Alan is already
installed. Browsers start without a window, without admin rights and with an empty profile that is deleted again.
Containers, networks and volumes start with alan-trial-; others are left alone.

-Rehearse container     without admin rights: a third container takes the place of Windows
-Rehearse <pipe>        without admin rights: a service without adapter that answers there; no data goes through Alan
#>
param(
    [string] $Installer = (Get-ChildItem (Join-Path (Split-Path $PSScriptRoot) 'Alan_*_x64-setup.exe') | Sort-Object LastWriteTime | Select-Object -Last 1).FullName,
    [string] $TestRoot = (Join-Path (Split-Path $PSScriptRoot) 'root.crt'),
    [int] $Port = 8793,
    [string] $Log = (Join-Path (Split-Path $PSScriptRoot) ("trial-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date))),
    [string] $Rehearse
)
. "$PSScriptRoot\test-common.ps1"

$hostName = 'host.docker.internal'
$game = "$PSScriptRoot\trial\alan-trial-game.exe"
$tool = "$PSScriptRoot\trial\trial.mjs"
$keys = @('-e', 'ALAN_KEY=8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394',
    '-e', 'ALAN_ADDRESS_KEY=48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd', '-e', "ALAN_CONTROL=http://${hostName}:$Port")
$containers = 'two', 'two-tools', 'two-game', 'three', 'three-tools', 'pc', 'pc-tools', 'pc-game', 'page', 'web-gateway-1', 'wrong-gateway-1', 'once'
$networks = 'lan', 'pages', 'web_internet', 'wrong_internet'
$volumes = 'web_state', 'wrong_state'

# --- Containers

function Invoke-Docker {
    $ErrorActionPreference = 'Continue'
    # Windows PowerShell passes quotes on only with a backslash.
    $fixed = @($args | ForEach-Object { "$_".Replace('"', '\"') })
    $out = & docker.exe @fixed 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { throw "docker $($args[0]) $($args[1]): $(($out | Select-Object -Last 5) -join ' ')" }
    $out -join "`n"
}

function Remove-Containers {
    $ErrorActionPreference = 'Continue'
    & docker.exe rm -f -v @($containers | ForEach-Object { "alan-trial-$_" }) 2>&1 | Out-Null
    foreach ($name in $networks) { & docker.exe network rm "alan-trial-$name" 2>&1 | Out-Null }
    foreach ($name in $volumes) { & docker.exe volume rm "alan-trial-$name" 2>&1 | Out-Null }
}

function Test-ContainersGone {
    -not ("$(Invoke-Docker ps -aq --filter 'name=^/alan-trial-')$(Invoke-Docker network ls -q --filter 'name=^alan-trial-')$(Invoke-Docker volume ls -q --filter 'name=^alan-trial-')".Trim())
}

function Start-Node([string] $name, [string[]] $options = @(), [string[]] $arguments = @()) {
    $box = @('--cap-add', 'NET_ADMIN', '--device', '/dev/net/tun', '--sysctl', 'net.ipv4.ip_forward=0', '--network', 'alan-trial-lan')
    [void](Invoke-Docker run -d --name "alan-trial-$name" @box @keys @options alan-trial-node daemon --state /state @arguments)
    [void](Invoke-Docker run -d --name "alan-trial-$name-tools" --network "container:alan-trial-$name" --cap-add NET_ADMIN --entrypoint sleep alan-trial-tools infinity)
}

function Ask-Node([string] $name, [string] $do, [hashtable] $fields = @{}) {
    $answer = Invoke-Docker exec "alan-trial-$name" alan ctl (@{ do = $do } + $fields | ConvertTo-Json -Compress -Depth 5)
    $answer | ConvertFrom-Json
}

function Switch-NodeOn([string] $name) {
    # Whoever switches on must stay connected.
    [void](Invoke-Docker exec -d "alan-trial-$name" alan ctl --hold '{"do":"on"}')
}

function Join-Node([string] $name, [string] $link) {
    $script:joining = $link
    Check "$name joins" { [bool](Ask-Node $name join @{ code = $joining }).room } 20
    Switch-NodeOn $name
}

function Get-NodeState([string] $name) { (Ask-Node $name hello @{ protocol = 2 }).state }

# What a program in the container sees.
function Use-Node([string] $name) { Invoke-Docker exec "alan-trial-$name-tools" node /trial.mjs @args }

function Start-Gateway([string] $label, [int] $udp, [string] $link) {
    $address = (Invoke-Docker run --rm --name alan-trial-once --entrypoint getent alan-trial-node ahostsv4 $hostName).Split(' ')[0]
    $settings = @{
        ALAN_CONTROL = "http://${hostName}:$Port"; ALAN_KEY = $keys[1].Split('=')[1]; ALAN_ADDRESS_KEY = $keys[3].Split('=')[1]
        ALAN_JOIN = $link; ALAN_PORT = "$udp"; ALAN_BIND = '127.0.0.1'; ALAN_EXTERNAL = "127.0.0.1:$udp"
        GATEWAY_IMAGE = 'alan-trial-gateway'; ALLOW_LOCAL = "tcp:${address}:$Port,tcp:${address}:3340"; GAME_NETWORK = 'alan-trial-pages'
        TLS_FOLDER = "$repo\tls\$label"; LABEL = $label; SITE = "$label.home.alan"; UPSTREAM = 'alan-trial-page:80'
    }
    foreach ($name in $settings.Keys) { Set-Item "env:$name" $settings[$name] }
    try { [void](Invoke-Docker compose -p "alan-trial-$label" -f "$repo\gateway\private\compose.yml" up -d --no-build) }
    finally { foreach ($name in $settings.Keys) { Remove-Item "env:$name" } }
}

# --- This PC, or what takes its place

function Ask-Pc([string] $do, [hashtable] $fields = @{}) {
    if ($Rehearse -eq 'container') { Ask-Node pc $do $fields } else { Ask $alan $do $fields }
}

function Get-PcState { if ($Rehearse -eq 'container') { Get-NodeState pc } else { Get-State $alan } }

function Get-Member([string] $name) { (Get-PcState).rooms | ForEach-Object { $_.members } | Where-Object name -eq $name | Select-Object -First 1 }

# What a program without admin rights sees.
function Use-Pc {
    if ($Rehearse -eq 'container') { return Use-Node pc @args }
    Invoke-Unprivileged "& '$game' '$tool' $($args -join ' ')"
}

# As if the player had clicked "Allow" for his game. Then only Alan's own filter keeps a port closed.
function Set-GamePermission([bool] $on) {
    if ($Rehearse) { return }
    if ($on) { New-NetFirewallRule -DisplayName 'alan-trial' -Group 'alan-trial' -Direction Inbound -Action Allow -Program $game | Out-Null }
    else { Get-NetFirewallRule -Group 'alan-trial' -ErrorAction SilentlyContinue | Remove-NetFirewallRule }
}

function Start-PcGame {
    $ports = 'tcp:3979 udp:3979 tcp:8124 udp:8124 tcp:8125'
    if ($Rehearse -eq 'container') {
        $list = $ports.Split(' ')
        [void](Invoke-Docker run -d --name alan-trial-pc-game --network container:alan-trial-pc alan-trial-tools listen pc @list)
    } else {
        # Windows asks about a program that listens and has no rule yet, so it gets its rule first.
        Set-GamePermission $true
        Start-Unprivileged "`$p = Start-Process '$game' '`"$tool`" listen pc $ports' -PassThru -WindowStyle Hidden; New-Item '$env:TEMP\alan-beside-$PID.ps1.ready' | Out-Null; while (-not (Test-Path '$env:TEMP\alan-beside-$PID.ps1.stop') -and (Get-Date) -lt `$end.AddSeconds(120)) { Start-Sleep -Milliseconds 100 }; `$p.Kill()"
    }
    Check 'the game on this PC runs' { (Use-Pc open tcp 127.0.0.1 3979) -eq 'open pc' } 10
}

# The text of the page, or the browser's error.
function Get-Page([string] $browser, [string] $url) {
    if ($Rehearse -eq 'container') {
        $name = ([Uri]$url).Host
        $ip = (Invoke-Docker exec alan-trial-pc getent ahostsv4 $name).Split(' ')[0]
        [void](Invoke-Docker cp $TestRoot alan-trial-pc-tools:/root.crt)
        return $(try { Invoke-Docker exec alan-trial-pc-tools curl -s -S -m 8 --cacert /root.crt --resolve "${name}:443:$ip" $url } catch { "$_" })
    }
    Use-Pc browse "'$browser'" "'$env:TEMP\alan-trial-browser-$PID'" $url
}

function Show-Speed([string] $how) {
    Say "      ${how}: round trip $(Use-Pc rtt $ip.two 3980); to this PC $(Use-Pc speed $ip.two 3980 down 25); from this PC $(Use-Pc speed $ip.two 3980 up 25)"
}

function Get-RelayBytes {
    $text = Invoke-Docker exec alan-trial-two-tools nft list counter inet trial relayed
    if ($text -notmatch 'bytes (\d+)') { throw 'no counter' }
    [long]$Matches[1]
}

# --- The steps

$data = -not $Rehearse -or $Rehearse -eq 'container'
$steps = {
    Say '== this PC'
    if (-not $Rehearse) {
        Install-Alan 'the installer'
        New-Item -ItemType Directory "$state\$sid" | Out-Null
        [IO.File]::WriteAllText("$state\$sid\alan.key", '02' * 32)
        $script:alan = Connect-Alan
    } elseif ($Rehearse -eq 'container') {
        [void](Invoke-Docker network create alan-trial-lan)
        [void](Invoke-Docker run -d --name alan-trial-pc --network alan-trial-lan --cap-add NET_ADMIN --device /dev/net/tun @keys --entrypoint sh alan-trial-node -c "mkdir /state; printf $('02' * 32) > /state/alan.key; chmod 600 /state/alan.key; exec alan daemon --state /state")
        [void](Invoke-Docker run -d --name alan-trial-pc-tools --network container:alan-trial-pc --cap-add NET_ADMIN --entrypoint sleep alan-trial-tools infinity)
        Check 'its place is taken' { Get-NodeState pc } 10
    } else { $script:alan = Connect-Alan $Rehearse }
    $me = (Get-PcState).me.id
    Start-Control $me
    if ($Rehearse -eq 'container') { Switch-NodeOn pc } else { [void](Ask-Pc on) }
    Check 'switched on' { (Get-PcState).power -eq 'on' } 40
    [void](Ask-Pc admin_creators @{ device = $me; allowed = $true })
    $home_ = (Ask-Pc create_room @{ name = 'home' }).room
    $other = (Ask-Pc create_room @{ name = 'other' }).room
    [void](Ask-Pc lan_room @{ room = $home_ })
    $invite = { param($room) (Ask-Pc invite @{ room = $room; label = ''; hours = 1 }).link }

    Say '== a second machine, a third one in another room, and two gateways'
    if ($Rehearse -ne 'container') { [void](Invoke-Docker network create alan-trial-lan) }
    [void](Invoke-Docker network create --internal alan-trial-pages)
    [void](Invoke-Docker run -d --name alan-trial-page --network alan-trial-pages alan-trial-tools page 80)
    # Its port is open to this PC only. That gives a direct way in, as a forwarded port would.
    Start-Node two @('-p', '127.0.0.1:42470:42470/udp') @('--port', '42470', '--external', '127.0.0.1:42470')
    Start-Node three
    [void](Invoke-Docker run -d --name alan-trial-two-game --network container:alan-trial-two alan-trial-openttd)
    [void](Invoke-Docker exec -d alan-trial-two-tools node /trial.mjs listen two tcp:3980)
    foreach ($name in 'two', 'three') { Check "$name answers" { Ask-Node $name set_name @{ name = $name } } 10 }
    Join-Node two (& $invite $home_)
    Join-Node three (& $invite $other)
    Start-Gateway web 42471 (& $invite $home_)
    Start-Gateway wrong 42472 (& $invite $home_)
    $script:ip = @{}
    foreach ($name in 'two', 'three', 'web', 'wrong') {
        $script:one = $name
        Check "this PC is connected with $name" { $m = Get-Member $one; $m.path -and $m.path -ne 'none' } 60
        $script:ip[$name] = (Get-Member $name).ip
    }
    $script:ip.pc = (Get-PcState).me.ip
    foreach ($name in 'web', 'wrong') { [void](Ask-Pc set_site @{ room = $home_; name = $name; device = (Get-Member $name).id; short = $false }) }
    $script:hostedByTwo = @{ room = $home_; label = 'OpenTTD'; ports = @(@{ proto = 'udp'; port = 3979 }, @{ proto = 'tcp'; port = 3979 }, @{ proto = 'tcp'; port = 3980 }) }
    [void](Ask-Node two host $hostedByTwo)
    Check 'this PC sees what the other one hosts' { @((Get-PcState).rooms | ForEach-Object { $_.hosted }).label -contains 'OpenTTD' } 10
    Check 'a direct connection' { (Get-Member two).path -eq 'direct' } 20
    Say "      paths: $(('two', 'three', 'web', 'wrong' | ForEach-Object { $m = Get-Member $_; "$_ $($m.path) $($m.rtt_ms) ms" }) -join ', ')"

    if ($data) {
        Say '== finding a LAN game'
        Check 'OpenTTD in the container is found by broadcast' { $script:found = Use-Pc find $ip.pc; $found -like "*$($ip.two) after*" } 20
        Say "      found: $found"
        Check 'and answers by TCP' { $script:info = Use-Pc game $ip.two; $info -like '*Alan test*' } 5
        Say "      it says: $info"

        Say '== speed'
        Show-Speed (Get-Member two).path

        Say '== hosting on this PC'
        Start-PcGame
        # Before that, it must be sure that the way itself works.
        [void](Ask-Pc host @{ room = $other; label = 'control'; ports = @(@{ proto = 'tcp'; port = 8125 }) })
        Check 'the other room reaches what is hosted for it' { (Use-Node three open tcp $ip.pc 8125) -eq 'open pc' } 10
        $closed = { param($who, $port) (Use-Node $who open tcp $ip.pc $port) -eq 'closed' -and (Use-Node $who open udp $ip.pc $port) -eq 'closed' }
        Check 'not hosted: closed, although Windows Firewall would allow it' { & $closed two 3979 }
        [void](Ask-Pc host @{ room = $home_; label = 'Game'; ports = @(@{ proto = 'udp'; port = 3979 }, @{ proto = 'tcp'; port = 3979 }) })
        # Now the permission can only be the one from Alan.
        Set-GamePermission $false
        Check 'hosted: the container finds it by broadcast' { $script:found = Use-Node two find $ip.two; $found -like "*$($ip.pc) after*" } 10
        Say "      found: $found"
        Check 'and connects by TCP and UDP' { (Use-Node two open tcp $ip.pc 3979) -eq 'open pc' -and (Use-Node two open udp $ip.pc 3979) -eq 'open pc' } 5
        Set-GamePermission $true
        Check 'another open port stays closed' { & $closed two 8124 }
        Check 'the game is closed to the other room' { & $closed three 3979 }
        Check 'which does not find it either' { (Use-Node three find $ip.three) -notlike "*$($ip.pc)*" }
        [void](Ask-Pc unhost @{ game = ((Get-PcState).hosting | Where-Object label -eq 'Game').id })
        # Connections that exist may end in peace for a moment.
        Start-Sleep -Seconds 1
        Check 'no longer hosted: closed again' { & $closed two 3979 } 15
        Check 'and not found any more' { (Use-Node two find $ip.two) -notlike "*$($ip.pc)*" }
        [void](Ask-Pc unhost @{ game = ((Get-PcState).hosting | Where-Object label -eq 'control').id })
        Set-GamePermission $false
        Stop-Unprivileged

        Say '== https'
        $browsers = if ($Rehearse) { [ordered]@{ curl = 'curl' } } else {
            [ordered]@{ Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"; Chrome = "$env:ProgramFiles\Google\Chrome\Application\chrome.exe" }
        }
        foreach ($name in $browsers.Keys) {
            if (-not $Rehearse -and -not (Test-Path $browsers[$name])) { Say "      $name is not installed"; continue }
            $script:browser = $browsers[$name]
            Check "$name opens https://web.home.alan without a warning" { $script:page = Get-Page $browser 'https://web.home.alan/'; $page -like '*The page of the trial*' } 20
            Check "$name refuses a certificate of another CA" { $script:page = Get-Page $browser 'https://wrong.home.alan/'; $page -match 'ERR_CERT_AUTHORITY_INVALID|failed to verify the legitimacy' } 10
            Say "      it says: $page"
        }
    }

    Say '== own relay on this PC'
    if ($Rehearse -eq 'container') { $relay = 'http://alan-trial-pc:3340' } else { $relay = "http://${hostName}:3340" }
    [void](Ask-Pc relay_host @{ on = $true; url = $relay })
    Check 'this PC uses it at once' { (Get-PcState).relay.own -eq $true } 15
    Check 'so does the container' { (Get-NodeState two).relay.own -eq $true } 40
    if (-not $Rehearse) {
        Check 'Windows Firewall lets in its port, for Alan only' {
            $rule = @(Get-OurFirewallRules | Where-Object { $_ -like '*|Name=Alan: relay TCP 3340|*' })
            $rule.Count -eq 1 -and $rule[0] -like "*|Action=Allow|*|Dir=In|Protocol=6|*LPort=3340|*App=$program\alan-service.exe|*"
        } 5
    }
    Check 'the direct connection stays direct' { (Get-Member two).path -eq 'direct' }
    # From now on no UDP comes in there, so the open connection has to go on through a relay, and then through ours.
    [void](Invoke-Docker exec alan-trial-two-tools nft 'table inet trial { counter relayed {}; counter blocked {}; chain in { type filter hook input priority 0; iifname "eth0" meta l4proto udp counter name blocked drop; iifname "eth0" tcp sport 3340 counter name relayed; }; chain out { type filter hook output priority 0; oifname "eth0" tcp dport 3340 counter name relayed; }; }')
    Check 'without UDP the open connection goes through a relay' { (Get-Member two).path -eq 'relayed' } 60
    Check 'both still name ours' { (Get-PcState).relay.own -and (Get-NodeState two).relay.own }
    if ($data) {
        Check 'and it moves to ours' {
            $before = Get-RelayBytes
            $script:moved = Use-Pc speed $ip.two 3980 down 3
            $moved -like '*Mbit/s' -and (Get-RelayBytes) - $before -gt 3e6
        } 45
    }
    if ($data) {
        Check 'data arrives' { (Use-Pc open tcp $ip.two 3980) -eq 'open two' } 20
        $bytes = Get-RelayBytes
        Say "      10 MB through it: $(Use-Pc speed $ip.two 3980 down 10)"
        $script:through = (Get-RelayBytes) - $bytes
        Check 'the 10 MB went between the container and our relay' { $through -gt 10e6 }
        Say ("      {0:n1} MB on its port" -f ($through / 1e6))
        Show-Speed (Get-Member two).path
    }
    [void](Ask-Pc relay_host @{ on = $false; url = $relay })
    if (-not $Rehearse) { Check 'without the relay, its firewall rule is gone' { -not (@(Get-OurFirewallRules) -like '*relay TCP*') } 10 }
    [void](Ask-Pc off)
    if (-not $Rehearse) { Check-Clean 'switched off' 15 }
}

$alsoRemove = {
    Set-GamePermission $false
    Remove-Containers
    Check 'no container, network or volume of the trial is left' { Test-ContainersGone } 5
}

# Before anything is changed.
foreach ($image in 'node', 'gateway', 'openttd', 'tools') { [void](Invoke-Docker image inspect "alan-trial-$image" --format ok) }
Get-ChildItem $env:TEMP -Filter 'alan-trial-browser-*' | Remove-Item -Recurse -Force
foreach ($file in $game, $tool, "$repo\tls\web\server.pem", "$repo\tls\wrong\server.pem") { if (-not (Test-Path $file)) { throw "$file is missing: run prepare.ps1" } }
if (Get-NetTCPConnection -LocalPort $Port, 3340 -State Listen -ErrorAction SilentlyContinue) { throw "port $Port or 3340 is in use" }
Remove-Containers

if (-not $Rehearse) { Test-Alan $steps }
try { . $steps } catch {
    Say "FAIL  the rehearsal broke off: $($_.Exception.Message) at line $($_.InvocationInfo.ScriptLineNumber)"
    [void]$failed.Add('the rehearsal ran to its end')
} finally {
    foreach ($connection in @($connections)) { $connection.Stream.Dispose() }
    & $alsoRemove
    if ($worker) { & taskkill.exe /T /F /PID $worker.Id 2>&1 | Out-Null }
    Remove-Item "$repo\harness\run\worker-$Port" -Recurse -Force -ErrorAction SilentlyContinue
    Say "$($failed.Count) failed"
}
exit $failed.Count
