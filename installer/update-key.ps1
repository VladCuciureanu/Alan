# The public key for updates, for build.ps1 and release.ps1. `tauri signer generate` writes it as a .pub file: a comment
# and the key itself, packed once more into Base64.

function Read-Packed([string] $text) {
    [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($text.Trim()))
}

# Takes the .pub file or its content, and answers with the line that is the key.
function Read-UpdateKey([string] $key) {
    if (Test-Path -LiteralPath $key) { $key = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $key).ProviderPath) }
    try {
        $line = (Read-Packed $key).Split("`n")[1].Trim()
        $bytes = [Convert]::FromBase64String($line)
    } catch { throw 'This is not the public key that "tauri signer generate" wrote' }
    # A private key has another length, so it can never get into the program.
    if ($bytes.Length -ne 42) { throw 'This is not the public key that "tauri signer generate" wrote' }
    $line
}

# The number of the key, which its signatures carry as well.
function Get-KeyNumber([string] $line) {
    [BitConverter]::ToString([Convert]::FromBase64String($line), 2, 8)
}
