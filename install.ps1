# Build bluekvm, install it in %LOCALAPPDATA%\Programs\bluekvm and create shortcuts
# in the Start menu and on the desktop.
# Run powershell -ExecutionPolicy Bypass -File install.ps1
# See docs/setup.md for the Windows prerequisites.
# Keep the UTF-8 BOM for Windows PowerShell 5.1.
Set-Location $PSScriptRoot

# An existing console may not pick up NASM or rustup after installation.
foreach ($dir in "$env:ProgramFiles\NASM", "$env:LOCALAPPDATA\bin\NASM", "$env:USERPROFILE\.cargo\bin") {
    if ((Test-Path $dir) -and ($env:Path -notlike "*$dir*")) { $env:Path = "$dir;$env:Path" }
}
# Fall back to the CMake distributed with Visual Studio Build Tools.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Get-Command cmake -ErrorAction SilentlyContinue) -and (Test-Path $vswhere)) {
    $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.CMake.Project -property installationPath
    if ($vs) { $env:Path = "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;$env:Path" }
}
foreach ($tool in 'cargo', 'cmake', 'nasm') {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        Write-Error "Missing ${tool}. See the Windows section in docs/setup.md."
        exit 1
    }
}
cargo build --locked --profile dist
if ($LASTEXITCODE) {
    Write-Error 'Build failed'
    exit 1
}
$dir = "$env:LOCALAPPDATA\Programs\bluekvm"
$exe = "$dir\bluekvm.exe"
New-Item -ItemType Directory -Force $dir | Out-Null
try {
    Copy-Item target\dist\bluekvm.exe $exe -Force -ErrorAction Stop
} catch {
    Write-Error "Could not replace bluekvm.exe. Close bluekvm and run install.ps1 again. ($_)"
    exit 1
}

# Match APP_ID in bluekvm/src/win.rs so the pinned shortcut and the running app
# share one taskbar button and use the icon embedded in the executable.
if (-not ('BluekvmShortcut' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;

public static class BluekvmShortcut {
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class ShellLink {}

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
    interface IShellLinkW {
        void GetPath(IntPtr pszFile, int cch, IntPtr pfd, uint fFlags);
        void GetIDList(out IntPtr ppidl);
        void SetIDList(IntPtr pidl);
        void GetDescription(IntPtr pszName, int cch);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string pszName);
        void GetWorkingDirectory(IntPtr pszDir, int cch);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string pszDir);
        void GetArguments(IntPtr pszArgs, int cch);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string pszArgs);
        void GetHotkey(out short wHotkey);
        void SetHotkey(short wHotkey);
        void GetShowCmd(out int iShowCmd);
        void SetShowCmd(int iShowCmd);
        void GetIconLocation(IntPtr pszIconPath, int cch, out int iIcon);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string pszIconPath, int iIcon);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string pszPathRel, uint dwReserved);
        void Resolve(IntPtr hwnd, uint fFlags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string pszFile);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99")]
    interface IPropertyStore {
        void GetCount(out uint count);
        void GetAt(uint index, out PropertyKey key);
        void GetValue(ref PropertyKey key, out PropVariant value);
        void SetValue(ref PropertyKey key, ref PropVariant value);
        void Commit();
    }

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    struct PropertyKey { public Guid FormatId; public uint PropertyId; }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    struct PropVariant { [FieldOffset(0)] public ushort vt; [FieldOffset(8)] public IntPtr pwszVal; }

    public static void Create(string path, string target, string args, string workdir,
                              string icon, string description, string appId) {
        var link = (IShellLinkW)new ShellLink();
        link.SetPath(target);
        link.SetArguments(args);
        link.SetWorkingDirectory(workdir);
        link.SetIconLocation(icon, 0);
        link.SetDescription(description);
        // System.AppUserModel.ID
        var key = new PropertyKey { FormatId = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), PropertyId = 5 };
        var value = new PropVariant { vt = 31 /* VT_LPWSTR */, pwszVal = Marshal.StringToCoTaskMemUni(appId) };
        try {
            var store = (IPropertyStore)link;
            store.SetValue(ref key, ref value);
            store.Commit();
        } finally {
            Marshal.FreeCoTaskMem(value.pwszVal);
        }
        ((IPersistFile)link).Save(path, true);
        // Refresh the icons in Explorer and the taskbar.
        SHChangeNotify(0x2000 /* SHCNE_UPDATEITEM */, 0x5 /* SHCNF_PATHW */, path, IntPtr.Zero);
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern void SHChangeNotify(int eventId, uint flags, string item1, IntPtr item2);
}
'@
}
# Windows copies a pinned shortcut instead of tracking the original.
# Update existing pins that still refer to the Python executable or its icon.
$links = "$([Environment]::GetFolderPath('Programs'))\bluekvm.lnk", "$([Environment]::GetFolderPath('Desktop'))\bluekvm.lnk"
$pinned = "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\bluekvm.lnk"
if (Test-Path $pinned) { $links += $pinned }
foreach ($link in $links) {
    [BluekvmShortcut]::Create($link, $exe, '', $dir, $exe, 'Control your Mac from this laptop', 'bluekvm')
}
Write-Host "Installed $exe and created Start menu and desktop shortcuts."
