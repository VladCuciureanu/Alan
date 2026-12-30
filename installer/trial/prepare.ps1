<#
Everything of the trial that needs no admin rights: images, certificates, the installer, and a frozen copy of what
test-trial.ps1 uses. Needs Docker, Rust, Node, `npm ci` in app\ and worker\, and a test CA (crates\pki\README.md).

    C:\src\alan\installer\trial\prepare.ps1
    C:\src\alan\installer\trial\prepare.ps1 -SkipInstaller      keeps the installer that is there
#>
param([string] $Out, [string] $Wintun = 'C:\Program Files\Tailscale\wintun.dll', [switch] $SkipInstaller, [switch] $SkipImages)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
if (-not $Out) { $Out = "$repo\target\trial-run" }
$ca = "$repo\target\test-ca"

function Invoke-Program([string] $what, [scriptblock] $run) {
    $ErrorActionPreference = 'Continue'
    & $run
    if ($LASTEXITCODE -ne 0) { throw "$what failed ($LASTEXITCODE)" }
}

if (-not $SkipImages) {
    foreach ($image in @('node', "$repo\harness\images\node.Dockerfile", $repo), @('gateway', "$repo\gateway\Dockerfile", $repo),
        @('openttd', "$repo\harness\images\openttd.Dockerfile", "$repo\harness\images"), @('tools', "$PSScriptRoot\tools.Dockerfile", $PSScriptRoot)) {
        "image: $($image[0])"
        Invoke-Program 'docker' { docker build -q -t "alan-trial-$($image[0])" -f $image[1] $image[2] }
    }
}

$target = $env:CARGO_TARGET_DIR
try {
    $env:CARGO_TARGET_DIR = "$repo\target\pki"
    Invoke-Program 'cargo' { cargo build -q -p alan-pki --manifest-path "$repo\Cargo.toml" }
} finally { $env:CARGO_TARGET_DIR = $target }
$pki = "$repo\target\pki\debug\alan-pki.exe"
# The test CA: made once, and again after somebody deleted it. The installer carries its root.
if (-not (Test-Path "$ca\root.key")) {
    if ($SkipInstaller) { throw "no test CA in ${ca}: run this without -SkipInstaller" }
    Invoke-Program 'alan-pki' { & $pki init $ca | Out-Null }
}

New-Item -ItemType Directory -Force $Out | Out-Null
if (-not $SkipInstaller) {
    & "$repo\installer\build.ps1" -Control http://127.0.0.1:8793 -Wintun $Wintun -RootCertificate "$ca\root.crt" -Out $Out `
        -AlanKey 8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394 `
        -AddressKey 48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd
}

# One server's certificate from the test CA, and one from a CA that nobody trusts. It lives only as long as this script.
$other = Join-Path $env:TEMP "alan-trial-ca-$PID"
try {
    Invoke-Program 'alan-pki' { & $pki init $other | Out-Null }
    Invoke-Program 'alan-pki' { & $pki issue --dir $ca --name web.home.alan --out "$Out\tls\web" }
    Invoke-Program 'alan-pki' { & $pki issue --dir $other --name wrong.home.alan --out "$Out\tls\wrong" }
} finally { Remove-Item $other -Recurse -Force -ErrorAction SilentlyContinue }

"copying to $Out"
Copy-Item "$ca\root.crt" $Out -Force
foreach ($part in 'installer', 'harness', 'gateway', 'worker') { Remove-Item "$Out\$part" -Recurse -Force -ErrorAction SilentlyContinue }
New-Item -ItemType Directory "$Out\installer\trial", "$Out\harness", "$Out\gateway\private", "$Out\worker" | Out-Null
Copy-Item "$repo\installer\test-*.ps1" "$Out\installer"
Copy-Item "$PSScriptRoot\trial.mjs" "$Out\installer\trial"
# Another path than Node's own, so that Windows Firewall has no rule for it: a game that was never started before.
Copy-Item (Get-Command node).Source "$Out\installer\trial\alan-trial-game.exe"
Copy-Item "$repo\harness\worker.mjs" "$Out\harness"
Copy-Item "$repo\gateway\gateway.yml", "$repo\gateway\common.caddy" "$Out\gateway"
Copy-Item "$repo\gateway\private\compose.yml", "$repo\gateway\private\Caddyfile" "$Out\gateway\private"
Copy-Item "$repo\worker\src", "$repo\worker\node_modules" "$Out\worker" -Recurse
Copy-Item "$repo\worker\wrangler.jsonc", "$repo\worker\tsconfig.json", "$repo\worker\package.json" "$Out\worker"
"ready: $Out"
