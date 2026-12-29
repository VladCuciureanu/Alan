<# Gives helper.ps1 one order, for example: ask.ps1 @{ do = 'run'; command = 'ipconfig' }. A picture goes into -Picture. #>
param([Parameter(Mandatory)] [hashtable] $Order, [string] $Picture)
$ErrorActionPreference = 'Stop'
$pipe = New-Object IO.Pipes.NamedPipeClientStream '.', 'alan-friend-vm', 'InOut'
try {
    $pipe.Connect(5000)
    $bytes = (New-Object Text.UTF8Encoding $false).GetBytes((ConvertTo-Json $Order -Compress) + "`n")
    $pipe.Write($bytes, 0, $bytes.Length)
    $answer = (New-Object IO.StreamReader $pipe, ([Text.Encoding]::UTF8)).ReadLine() | ConvertFrom-Json
} finally { $pipe.Dispose() }
if (-not $answer.ok) { throw $answer.answer }
if ($Picture) { [IO.File]::WriteAllBytes($Picture, [Convert]::FromBase64String($answer.answer)); $Picture } else { $answer.answer }
