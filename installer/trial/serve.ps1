<#
Serves the files of a folder on https://localhost, for trying an update inside a VM. Alan takes updates only over https, so this makes a
certificate, lets the VM trust it, and takes that back at the end. Needs a PowerShell with admin rights.

    powershell -ExecutionPolicy Bypass -File serve.ps1 -Folder new
#>
param([Parameter(Mandatory)] [string] $Folder, [int] $Port = 8795)
$ErrorActionPreference = 'Stop'
$Folder = (Resolve-Path -LiteralPath $Folder).ProviderPath
$pc = Get-CimInstance Win32_ComputerSystem
if ("$($pc.Manufacturer) $($pc.Model)" -notmatch 'Virtual|VMware|QEMU|Xen') {
    throw 'This is no virtual machine. No real PC should trust a certificate that was made for a trial'
}

$rsa = [Security.Cryptography.RSA]::Create(2048)
$request = New-Object Security.Cryptography.X509Certificates.CertificateRequest (
    'CN=Alan update trial', $rsa, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
$names = New-Object Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder
$names.AddDnsName('localhost')
$request.CertificateExtensions.Add($names.Build())
$made = $request.CreateSelfSigned([DateTimeOffset]::Now.AddDays(-1), [DateTimeOffset]::Now.AddDays(2))
# Windows serves only with a key that went through a file format once.
$certificate = New-Object Security.Cryptography.X509Certificates.X509Certificate2 (, $made.Export('Pfx'))

$roots = New-Object Security.Cryptography.X509Certificates.X509Store 'Root', 'LocalMachine'
$roots.Open('ReadWrite')
$public = New-Object Security.Cryptography.X509Certificates.X509Certificate2 (, $made.RawData)
$roots.Add($public)

$listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback), $Port
try {
    $listener.Start()
    "https://localhost:$Port/ has the files of $Folder. Ctrl+C ends it."
    while ($true) {
        # Waiting in steps, because Ctrl+C does not reach a call that waits.
        while (-not $listener.Pending()) { Start-Sleep -Milliseconds 100 }
        $client = $listener.AcceptTcpClient()
        try {
            $client.ReceiveTimeout = 5000
            $stream = New-Object Net.Security.SslStream $client.GetStream()
            $stream.AuthenticateAsServer($certificate, $false, [Security.Authentication.SslProtocols]::Tls12, $false)
            $reader = New-Object IO.StreamReader $stream
            $path = $reader.ReadLine().Split(' ')[1]
            while ($reader.ReadLine()) {}
            $name = Split-Path $path -Leaf
            $file = Join-Path $Folder $name
            $status = '200 OK'
            if ($name -and (Test-Path -LiteralPath $file -PathType Leaf)) { $body = [IO.File]::ReadAllBytes($file) } else {
                $status = '404 Not Found'
                $body = New-Object byte[] 0
            }
            $head = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 $status`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n")
            $stream.Write($head, 0, $head.Length)
            $stream.Write($body, 0, $body.Length)
            $stream.Flush()
            '{0:HH:mm:ss}  {1}  {2}' -f (Get-Date), $status, $path
        } catch { "$_" } finally { $client.Dispose() }
    }
} finally {
    $listener.Stop()
    $roots.Remove($public)
    $roots.Close()
    $certificate.Reset()
}
