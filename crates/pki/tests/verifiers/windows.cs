// Windows' own verifier (CryptoAPI, which Schannel uses), with a root that exists in memory only.
// Nothing is added to a certificate store. Arguments: folder with the cases.
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;

foreach (var line in File.ReadLines(Path.Combine(args[0], "cases.txt")))
{
    var f = line.Split(' ');
    X509Certificate2Collection Read(string part)
    {
        var certs = new X509Certificate2Collection();
        certs.ImportFromPemFile(Path.Combine(args[0], $"{f[0]}.{part}.pem"));
        return certs;
    }
    using var chain = new X509Chain();
    chain.ChainPolicy.TrustMode = X509ChainTrustMode.CustomRootTrust;
    chain.ChainPolicy.CustomTrustStore.AddRange(Read("root"));
    chain.ChainPolicy.ExtraStore.AddRange(Read("chain"));
    chain.ChainPolicy.RevocationMode = X509RevocationMode.NoCheck;
    chain.ChainPolicy.DisableCertificateDownloads = true;
    var code = f[2] == "code";
    chain.ChainPolicy.ApplicationPolicy.Add(new Oid(code ? "1.3.6.1.5.5.7.3.3" : "1.3.6.1.5.5.7.3.1"));
    var built = chain.Build(Read("leaf")[0]);
    var problems = string.Join(",", chain.ChainStatus.Select(s => s.Status));
    var policy = code ? 0 : Native.CheckHost(chain.SafeHandle!.DangerousGetHandle(), f[1]);
    Console.WriteLine($"windows {f[0]} {(built && policy == 0 ? "accept" : "refuse")} {problems} policy=0x{policy:X8}");
}

static unsafe class Native
{
    [StructLayout(LayoutKind.Sequential)]
    struct SslPara { public uint Size, AuthType, Checks; public char* Host; }

    [StructLayout(LayoutKind.Sequential)]
    struct Para { public uint Size, Flags; public void* Extra; }

    [StructLayout(LayoutKind.Sequential)]
    struct Status { public uint Size, Error; public int Chain, Element; public void* Extra; }

    [DllImport("crypt32.dll", SetLastError = true)]
    static extern int CertVerifyCertificateChainPolicy(nint policy, nint chain, Para* para, Status* status);

    // The check that a TLS client on Windows makes after building the chain.
    public static uint CheckHost(nint chain, string host)
    {
        fixed (char* name = host)
        {
            var ssl = new SslPara { Size = (uint)sizeof(SslPara), AuthType = 2 /* server */, Host = name };
            var para = new Para { Size = (uint)sizeof(Para), Extra = &ssl };
            var status = new Status { Size = (uint)sizeof(Status) };
            if (CertVerifyCertificateChainPolicy(4 /* SSL */, chain, &para, &status) == 0)
                throw new System.ComponentModel.Win32Exception();
            return status.Error;
        }
    }
}
