# Run the real MUI pages on a private desktop. The fixture posts its own Next
# button notifications and records the displayed controls. Never switch desktops.
param([string] $Installer, [string] $Destination, [switch] $HoldUninstallPrompt)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class FixtureWizard {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct StartupInfo {
        public int cb;
        public string reserved, desktop, title;
        public int x, y, width, height, columns, rows, fill, flags;
        public short show, reservedSize;
        public IntPtr reservedData, stdin, stdout, stderr;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInfo { public IntPtr process, thread; public int pid, tid; }
    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, int access, IntPtr security);
    [DllImport("user32")] private static extern bool CloseDesktop(IntPtr desktop);
    private delegate bool WindowCallback(IntPtr window, IntPtr arg);
    [DllImport("user32")] private static extern bool EnumDesktopWindows(IntPtr desktop, WindowCallback callback, IntPtr arg);
    [DllImport("user32")] private static extern uint GetWindowThreadProcessId(IntPtr window, out int pid);
    [DllImport("user32")] private static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32")] private static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32")] private static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateProcess(string exe, StringBuilder args, IntPtr ps, IntPtr ts, bool inherit,
        int flags, IntPtr environment, string cwd, ref StartupInfo startup, out ProcessInfo info);
    [DllImport("kernel32")] private static extern uint WaitForSingleObject(IntPtr handle, uint timeout);
    [DllImport("kernel32")] private static extern bool GetExitCodeProcess(IntPtr handle, out int code);
    [DllImport("kernel32")] private static extern bool TerminateProcess(IntPtr handle, uint code);
    [DllImport("kernel32")] private static extern bool CloseHandle(IntPtr handle);

    private static IntPtr FindConfirmation(IntPtr desktop, int pid) {
        IntPtr found = IntPtr.Zero;
        EnumDesktopWindows(desktop, delegate(IntPtr window, IntPtr unused) {
            int owner;
            GetWindowThreadProcessId(window, out owner);
            // An owned, visible OK/Cancel dialog, separate from the main wizard.
            if (owner == pid && IsWindowVisible(window) && GetWindow(window, 4) != IntPtr.Zero
                && GetDlgItem(window, 1) != IntPtr.Zero && GetDlgItem(window, 2) != IntPtr.Zero) found = window;
            return found == IntPtr.Zero;
        }, IntPtr.Zero);
        return found;
    }

    public static int Run(string exe, string dest, bool holdPrompt) {
        string name = "PFVRCT-" + Guid.NewGuid().ToString("N");
        IntPtr desktop = CreateDesktop(name, IntPtr.Zero, IntPtr.Zero, 0, 0x1ff, IntPtr.Zero);
        if (desktop == IntPtr.Zero) throw new Win32Exception();
        try {
            var startup = new StartupInfo { cb = Marshal.SizeOf(typeof(StartupInfo)), desktop = name };
            var args = new StringBuilder("\"" + exe + (holdPrompt ? "\" /P /PROMPTTEST _?=" : "\" /P /WIZARD /D=") + dest);
            ProcessInfo info;
            if (!CreateProcess(exe, args, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref startup, out info))
                throw new Win32Exception();
            try {
                if (holdPrompt) {
                    string dir = Path.GetDirectoryName(exe);
                    var deadline = System.Diagnostics.Stopwatch.StartNew();
                    while (deadline.ElapsedMilliseconds < 100000 && WaitForSingleObject(info.process, 50) == 258) {
                        IntPtr confirmation = FindConfirmation(desktop, info.pid);
                        if (confirmation == IntPtr.Zero) continue;
                        string ready = Path.Combine(dir, "prompt-open");
                        if (!File.Exists(ready)) File.WriteAllText(ready, "");
                        if (File.Exists(Path.Combine(dir, "release-prompt"))) {
                            // Click Cancel only after B has completed.
                            if (!PostMessageW(GetDlgItem(confirmation, 2), 0xF5 /* BM_CLICK */, IntPtr.Zero, IntPtr.Zero))
                                throw new Win32Exception();
                            break;
                        }
                    }
                }
                if (WaitForSingleObject(info.process, holdPrompt ? 5000u : 100000u) != 0) {
                    TerminateProcess(info.process, 3);
                    WaitForSingleObject(info.process, 5000);
                    throw new TimeoutException("Fixture wizard did not finish");
                }
                int code;
                if (!GetExitCodeProcess(info.process, out code)) throw new Win32Exception();
                return code;
            } finally { CloseHandle(info.thread); CloseHandle(info.process); }
        } finally { CloseDesktop(desktop); }
    }
}
'@
exit [FixtureWizard]::Run($Installer, $Destination, $HoldUninstallPrompt.IsPresent)
