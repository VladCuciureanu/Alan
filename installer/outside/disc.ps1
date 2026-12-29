<# Makes the small disc with the setup answers and Alan's installer. No admin rights needed. #>
param([Parameter(Mandatory)] [string] $Installer, [Parameter(Mandatory)] [string] $Out)
$ErrorActionPreference = 'Stop'
if (Test-Path $Out) { throw "$Out exists already" }
$folder = Join-Path ([IO.Path]::GetTempPath()) "alan-disc-$PID"
New-Item -ItemType Directory $folder | Out-Null
try {
    Copy-Item "$PSScriptRoot\answers.xml" "$folder\autounattend.xml"
    Copy-Item "$PSScriptRoot\friend.ps1", $Installer $folder
    Add-Type -TypeDefinition @'
using System; using System.IO; using System.Runtime.InteropServices; using System.Runtime.InteropServices.ComTypes;
public static class Disc {
    public static void Save(object image, string path) {
        var from = (IStream)image; var buffer = new byte[1 << 20]; IntPtr read = Marshal.AllocHGlobal(4);
        try { using (var to = new FileStream(path, FileMode.CreateNew)) while (true) {
            from.Read(buffer, buffer.Length, read); int n = Marshal.ReadInt32(read); if (n == 0) break; to.Write(buffer, 0, n);
        } } finally { Marshal.FreeHGlobal(read); }
    }
}
'@
    $image = New-Object -ComObject IMAPI2FS.MsftFileSystemImage
    $image.FileSystemsToCreate = 3   # ISO 9660 and Joliet, for the long names
    $image.VolumeName = 'ALANFRIEND'
    $image.Root.AddTree($folder, $false)
    $result = $image.CreateResultImage()
    $stream = $result.ImageStream
    [Disc]::Save($stream, $Out)
} finally {
    # They hold the files open.
    foreach ($o in $stream, $result, $image) { if ($o) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($o) } }
    [GC]::Collect(); [GC]::WaitForPendingFinalizers()
    Remove-Item $folder -Recurse -Force
}
