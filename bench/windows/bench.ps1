# Times Nabu, File Explorer and the command line on the same file jobs: bench.ps1 [result.json] [rounds]
# Runs in Windows PowerShell, in a temporary folder that it removes. It trashes its own test files and
# takes them out of the Recycle Bin again. Nothing else in the bin is touched.
param([string]$Out = "$PWD\windows.json", [int]$Rounds = 5, [int]$Small = 5000, [int]$BigMB = 1024, [string]$Nabu, [switch]$NoWindows)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;

[ComImport, Guid("947aab5f-0a5c-4c13-b4d6-4bf7836fc9f8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IFileOperation {
    void Advise(IntPtr sink, out uint cookie);
    void Unadvise(uint cookie);
    void SetOperationFlags(uint flags);
    void SetProgressMessage([MarshalAs(UnmanagedType.LPWStr)] string message);
    void SetProgressDialog(IntPtr dialog);
    void SetProperties(IntPtr properties);
    void SetOwnerWindow(IntPtr window);
    void ApplyPropertiesToItem(IntPtr item);
    void ApplyPropertiesToItems(IntPtr items);
    void RenameItem(IntPtr item, [MarshalAs(UnmanagedType.LPWStr)] string name, IntPtr sink);
    void RenameItems(IntPtr items, [MarshalAs(UnmanagedType.LPWStr)] string name);
    void MoveItem(IntPtr item, IntPtr folder, [MarshalAs(UnmanagedType.LPWStr)] string name, IntPtr sink);
    void MoveItems(IntPtr items, IntPtr folder);
    void CopyItem(IntPtr item, IntPtr folder, [MarshalAs(UnmanagedType.LPWStr)] string name, IntPtr sink);
    void CopyItems(IntPtr items, IntPtr folder);
    void DeleteItem(IntPtr item, IntPtr sink);
    void DeleteItems(IntPtr items);
    void NewItem(IntPtr folder, uint attributes, [MarshalAs(UnmanagedType.LPWStr)] string name, [MarshalAs(UnmanagedType.LPWStr)] string template, IntPtr sink);
    void PerformOperations();
    void GetAnyOperationsAborted([MarshalAs(UnmanagedType.Bool)] out bool aborted);
}

public static class Bench {
    [StructLayout(LayoutKind.Sequential)]
    struct Counters {
        public uint cb, PageFaultCount;
        public UIntPtr PeakWorkingSetSize, WorkingSetSize, a, b, c, d, PagefileUsage, PeakPagefileUsage;
    }
    delegate bool EnumProc(IntPtr window, IntPtr extra);
    [DllImport("kernel32.dll")] static extern bool K32GetProcessMemoryInfo(IntPtr process, out Counters counters, uint size);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern IntPtr ILCreateFromPathW(string path);
    [DllImport("shell32.dll")] static extern void ILFree(IntPtr list);
    [DllImport("shell32.dll", PreserveSig = false)] static extern void SHCreateShellItemArrayFromIDLists(uint count, IntPtr[] lists, out IntPtr array);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)] static extern void SHCreateItemFromParsingName(string path, IntPtr context, [In] ref Guid id, out IntPtr item);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc each, IntPtr extra);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);

    public static double PeakMB;

    public static double Run(string program, string arguments, string state, int okBelow, int limitMs) {
        var start = new ProcessStartInfo(program, arguments);
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        start.RedirectStandardOutput = true;
        start.RedirectStandardError = true;
        if (state != null) {
            start.EnvironmentVariables["LOCALAPPDATA"] = state;
            start.EnvironmentVariables["APPDATA"] = state;
        }
        var errors = new MemoryStream();
        var clock = Stopwatch.StartNew();
        using (var process = Process.Start(start)) {
            var handle = process.Handle;
            var read = new Thread(delegate() { process.StandardError.BaseStream.CopyTo(errors); });
            var drop = new Thread(delegate() { process.StandardOutput.BaseStream.CopyTo(Stream.Null); });
            read.Start();
            drop.Start();
            if (!process.WaitForExit(limitMs)) {
                process.Kill();
                process.WaitForExit();
                return -1;
            }
            double time = clock.Elapsed.TotalMilliseconds;
            read.Join();
            drop.Join();
            Counters counters;
            if (K32GetProcessMemoryInfo(handle, out counters, (uint)Marshal.SizeOf(typeof(Counters))))
                PeakMB = counters.PeakWorkingSetSize.ToUInt64() / 1048576.0;
            if (process.ExitCode >= okBelow)
                throw new Exception(program + " " + arguments + " ended with " + process.ExitCode + ": " + Encoding.UTF8.GetString(errors.ToArray()));
            return time;
        }
    }

    static Process server;

    // Nabu that is already running, like File Explorer is, and is asked over MCP.
    public static void Serve(string program, string state) {
        var start = new ProcessStartInfo(program, "--mcp");
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        start.RedirectStandardInput = true;
        start.RedirectStandardOutput = true;
        start.EnvironmentVariables["LOCALAPPDATA"] = state;
        start.EnvironmentVariables["APPDATA"] = state;
        // .NET would start the input with a byte order mark when the console uses UTF-8.
        var before = Console.InputEncoding;
        Console.InputEncoding = new UTF8Encoding(false);
        try { server = Process.Start(start); } finally { Console.InputEncoding = before; }
        Ask("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{},\"clientInfo\":{\"name\":\"bench\",\"version\":\"1\"}}}");
        Send("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}");
    }

    static void Send(string message) {
        var bytes = Encoding.UTF8.GetBytes(message + "\n");
        server.StandardInput.BaseStream.Write(bytes, 0, bytes.Length);
        server.StandardInput.BaseStream.Flush();
    }

    static string Ask(string message) {
        Send(message);
        string answer = server.StandardOutput.ReadLine();
        if (answer == null || answer.Contains("\"error\"") || answer.Contains("\"isError\":true")) throw new Exception("Nabu answered " + answer);
        return answer;
    }

    public static double Served(string from, string to) {
        string ops = "[{\"op\":\"copy\",\"from\":\"" + from.Replace("\\", "\\\\") + "\",\"to\":\"" + to.Replace("\\", "\\\\") + "\"}]";
        string message = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"propose_changes\",\"arguments\":{\"title\":\"Benchmark\",\"ops\":" + ops + "}}}";
        var clock = Stopwatch.StartNew();
        string answer = Ask(message);
        double time = clock.Elapsed.TotalMilliseconds;
        if (!answer.Contains("applied")) throw new Exception("Nabu answered " + answer);
        return time;
    }

    public static void StopServing() {
        if (server == null) return;
        server.StandardInput.Close();
        if (!server.WaitForExit(5000)) server.Kill();
        server = null;
    }

    // The same part of Windows that File Explorer uses for its file jobs, without its progress window.
    public static double Explorer(string job, string[] paths, string folder) {
        var type = Type.GetTypeFromCLSID(new Guid("3ad05575-8857-4850-9277-11b85bdb8e09"));
        var lists = new IntPtr[paths.Length];
        for (int i = 0; i < paths.Length; i++) lists[i] = ILCreateFromPathW(paths[i]);
        IntPtr items, to = IntPtr.Zero;
        SHCreateShellItemArrayFromIDLists((uint)lists.Length, lists, out items);
        foreach (var list in lists) ILFree(list);
        if (folder != null) {
            var id = new Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe");
            SHCreateItemFromParsingName(folder, IntPtr.Zero, ref id, out to);
        }
        var operation = (IFileOperation)Activator.CreateInstance(type);
        var clock = Stopwatch.StartNew();
        operation.SetOperationFlags(0x4 | 0x10 | 0x40 | 0x200 | 0x400);
        if (job == "copy") operation.CopyItems(items, to);
        else if (job == "move") operation.MoveItems(items, to);
        else operation.DeleteItems(items);
        operation.PerformOperations();
        double time = clock.Elapsed.TotalMilliseconds;
        bool aborted;
        operation.GetAnyOperationsAborted(out aborted);
        Marshal.ReleaseComObject(operation);
        Marshal.Release(items);
        if (to != IntPtr.Zero) Marshal.Release(to);
        if (aborted) throw new Exception("File Explorer stopped the " + job);
        return time;
    }

    public static void Fill(string folder, string name, int count, int size, bool random) {
        Directory.CreateDirectory(folder);
        var data = new byte[size];
        var numbers = new Random(7);
        for (int i = 0; i < count; i++) {
            if (random) numbers.NextBytes(data);
            File.WriteAllBytes(Path.Combine(folder, string.Format(name, i)), data);
        }
    }

    public static void Big(string path, int megabytes) {
        var data = new byte[1 << 20];
        var numbers = new Random(8);
        using (var file = File.Create(path))
            for (int i = 0; i < megabytes; i++) { numbers.NextBytes(data); file.Write(data, 0, data.Length); }
    }

    public static string Digest(string folder) {
        var files = Directory.GetFiles(folder, "*", SearchOption.AllDirectories);
        Array.Sort(files, StringComparer.Ordinal);
        var text = new StringBuilder();
        using (var sha = SHA256.Create())
            foreach (var path in files)
                using (var file = File.OpenRead(path))
                    text.Append(path.Substring(folder.Length)).Append(BitConverter.ToString(sha.ComputeHash(file)));
        return text.ToString();
    }

    public static string Plan(string job, string[] paths, string folder) {
        var text = new StringBuilder("{\"title\":\"Benchmark\",\"ops\":[");
        for (int i = 0; i < paths.Length; i++) {
            if (i > 0) text.Append(',');
            string from = paths[i].Replace("\\", "\\\\");
            if (job == "trash") text.Append("{\"op\":\"trash\",\"path\":\"" + from + "\"}");
            else text.Append("{\"op\":\"move\",\"from\":\"" + from + "\",\"to\":\"" + Path.Combine(folder, Path.GetFileName(paths[i])).Replace("\\", "\\\\") + "\"}");
        }
        return text.Append("]}").ToString();
    }

    // Takes only items out of the bin that were trashed from inside `folder`.
    public static int TakeOutOfBin(string bin, string folder) {
        int count = 0;
        if (!Directory.Exists(bin)) return 0;
        foreach (var info in Directory.GetFiles(bin, "$I*")) {
            byte[] data;
            try { data = File.ReadAllBytes(info); } catch (IOException) { continue; }
            if (data.Length < 28) continue;
            string from = BitConverter.ToInt64(data, 0) == 2
                ? Encoding.Unicode.GetString(data, 28, data.Length - 28)
                : Encoding.Unicode.GetString(data, 24, data.Length - 24);
            from = from.Split('\0')[0];
            if (!from.StartsWith(folder + "\\", StringComparison.OrdinalIgnoreCase)) continue;
            string item = Path.Combine(bin, "$R" + Path.GetFileName(info).Substring(2));
            if (File.Exists(item)) File.Delete(item);
            File.Delete(info);
            count++;
        }
        return count;
    }

    public static List<IntPtr> Windows(string kind) {
        var found = new List<IntPtr>();
        EnumWindows(delegate(IntPtr window, IntPtr extra) {
            var name = new StringBuilder(64);
            GetClassNameW(window, name, 64);
            if (name.ToString() == kind && IsWindowVisible(window)) found.Add(window);
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static double Window(string program, string arguments, string state, string kind, out double privateMB) {
        var before = Windows(kind);
        var start = new ProcessStartInfo(program, arguments);
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        if (state != null) {
            start.EnvironmentVariables["LOCALAPPDATA"] = state;
            start.EnvironmentVariables["APPDATA"] = state;
        }
        privateMB = 0;
        var clock = Stopwatch.StartNew();
        Process.Start(start).Dispose();
        while (clock.ElapsedMilliseconds < 15000) {
            foreach (var window in Windows(kind)) {
                if (before.Contains(window)) continue;
                double time = clock.Elapsed.TotalMilliseconds;
                Thread.Sleep(1500);
                uint id;
                GetWindowThreadProcessId(window, out id);
                using (var process = Process.GetProcessById((int)id)) privateMB = process.PrivateMemorySize64 / 1048576.0;
                PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero);
                Thread.Sleep(700);
                return time;
            }
            Thread.Sleep(1);
        }
        return -1;
    }
}
'@

if (-not $Nabu) {
    $Nabu = "$env:LOCALAPPDATA\Programs\Nabu Files\nabu.exe"
    if (-not (Test-Path $Nabu)) { $Nabu = (Get-Command nabu).Source }
}
$work = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "nabu-bench-$PID")).FullName
$work = (Get-Item -LiteralPath $work).FullName
$state = (New-Item -ItemType Directory "$work\state").FullName
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$bin = "$([IO.Path]::GetPathRoot($work))`$Recycle.Bin\$sid"
$home_drive = [IO.Path]::GetPathRoot($work)
$second = [IO.DriveInfo]::GetDrives() |
    Where-Object { $_.DriveType -eq 'Fixed' -and $_.IsReady -and $_.Name -ne $home_drive -and $_.AvailableFreeSpace -gt 3GB } |
    Select-Object -First 1
$other = $null
if ($second) { try { $other = (New-Item -ItemType Directory "$($second.Name)nabu-bench-$PID").FullName } catch { $second = $null } }

$results = [ordered]@{}
$memory = [ordered]@{ 'Nabu' = 0.0; 'Command line' = 0.0 }
$notes = @()
$limit = 300000

function Note([string]$Job, [string]$Tool, [double]$Time) {
    if (-not $results.Contains($Job)) { $results[$Job] = [ordered]@{} }
    if (-not $results[$Job].Contains($Tool)) { $results[$Job][$Tool] = @() }
    $results[$Job][$Tool] += [math]::Round($Time, 2)
    Write-Host ("{0,-38} {1,-14} {2,10:n1} ms" -f $Job, $Tool, $Time)
}
function Check([bool]$Good, [string]$Why) { if (-not $Good) { throw "wrong result: $Why" } }
function Count([string]$Folder) { [IO.Directory]::GetFiles($Folder, '*', 'AllDirectories').Count }
function Fresh([string]$Folder) {
    if (Test-Path -LiteralPath $Folder) { [IO.Directory]::Delete($Folder, $true) }
    [IO.Directory]::CreateDirectory($Folder).FullName
}
function Settle { Start-Sleep -Milliseconds 1000 }
function Invoke-Nabu([string]$Arguments) {
    $time = [Bench]::Run($Nabu, $Arguments, $state, 1, $limit)
    $memory['Nabu'] = [math]::Max($memory['Nabu'], [Bench]::PeakMB)
    $time
}
function Invoke-Plan([string]$Job, [string[]]$Paths, [string]$Folder) {
    [IO.File]::WriteAllText("$work\plan.json", [Bench]::Plan($Job, $Paths, $Folder))
    Settle
    Invoke-Nabu "apply `"$work\plan.json`" --yes"
}
function Invoke-Line([string]$Program, [string]$Arguments, [int]$OkBelow = 1) {
    $time = [Bench]::Run($Program, $Arguments, $null, $OkBelow, $limit)
    $memory['Command line'] = [math]::Max($memory['Command line'], [Bench]::PeakMB)
    $time
}
function Copy-Tree([string]$Tool, [string]$From, [string]$To) {
    switch ($Tool) {
        'Nabu' { Invoke-Nabu "copy `"$From`" `"$To/`"" }
        'File Explorer' { [Bench]::Explorer('copy', @($From), $To) }
        default { Invoke-Line 'robocopy.exe' "`"$From`" `"$To\tree`" /E /NFL /NDL /NJH /NJS /NP" 8 }
    }
}
function Move-Tree([string]$Tool, [string]$From, [string]$To) {
    switch ($Tool) {
        'Nabu' { Invoke-Nabu "move `"$From`" `"$To/`"" }
        'File Explorer' { [Bench]::Explorer('move', @($From), $To) }
        default { Invoke-Line 'robocopy.exe' "`"$From`" `"$To\moving`" /E /MOVE /NFL /NDL /NJH /NJS /NP" 8 }
    }
}
function Copy-Big([string]$Tool, [string]$To) {
    switch ($Tool) {
        'Nabu' { Invoke-Nabu "copy `"$big`" `"$To/`"" }
        'Nabu, running' { [Bench]::Served($big, "$To\big.bin") }
        'File Explorer' { [Bench]::Explorer('copy', @($big), $To) }
        default { Invoke-Line 'cmd.exe' "/d /c copy /b /y `"$big`" `"$To`"" }
    }
}

# Trashes a folder of files and puts them back. Returns whether it ended in time.
function Test-Trash([string]$Tool, [string]$Folder, [int]$Files, [string]$Label) {
    $paths = [IO.Directory]::GetFiles($Folder)
    if ($Tool -eq 'Nabu') {
        $time = Invoke-Plan 'trash' $paths $null
        if ($time -lt 0) {
            $script:notes += "Nabu: trash $Label files stopped after $($limit / 1000) s, with $($Files - (Count $Folder)) done"
            [Bench]::TakeOutOfBin($bin, $work) | Out-Null
            return
        }
        Note "Trash $Label files" $Tool $time
        Check ((Count $Folder) -eq 0) "$Tool trash"
        Settle
        $time = Invoke-Nabu 'undo'
        if ($time -lt 0) { $script:notes += "Nabu: undo of trash $Label files stopped after $($limit / 1000) s"; [Bench]::TakeOutOfBin($bin, $work) | Out-Null; return }
        Note "Undo trash of $Label files" $Tool $time
        Check ((Count $Folder) -eq $Files) "$Tool undo trash"
    } else {
        Settle
        Note "Trash $Label files" $Tool ([Bench]::Explorer('trash', $paths, $null))
        Check ((Count $Folder) -eq 0) "$Tool trash"
        $taken = [Bench]::TakeOutOfBin($bin, $work)
        Check ($taken -eq $Files) "$Tool put $taken of $Files files in the bin"
        [Bench]::Fill($Folder, 'photo {0}.jpg', $Files, 100, $false)
    }
}

try {
    Write-Host "Preparing files in $work"
    foreach ($i in 0..49) { [Bench]::Fill("$work\tree\$i", '{0}.bin', $Small / 50, 4096, $true) }
    [Bench]::Fill("$work\flat", 'photo {0}.jpg', $Small, 100, $false)
    [Bench]::Fill("$work\few", 'photo {0}.jpg', 500, 100, $false)
    [Bench]::Fill("$work\many", 'file {0}.txt', $Small * 2, 0, $false)
    $big = "$work\big.bin"
    [Bench]::Big($big, $BigMB)
    $tree_sum = [Bench]::Digest("$work\tree")
    $flat_sum = [Bench]::Digest("$work\flat")
    $big_sum = (Get-FileHash $big).Hash
    Start-Sleep 5

    $tools = 'Nabu', 'File Explorer', 'Command line'
    for ($r = 0; $r -lt $Rounds; $r++) {
        Write-Host "Round $($r + 1) of $Rounds"
        for ($k = 0; $k -lt 3; $k++) {
            $tool = $tools[($r + $k) % 3]

            if ($tool -eq 'Nabu') { Note 'List a folder of 10,000 files' $tool (Invoke-Nabu "list --json `"$work\many`"") }
            if ($tool -eq 'Command line') { Note 'List a folder of 10,000 files' $tool (Invoke-Line 'cmd.exe' "/d /c dir `"$work\many`"") }

            $to = Fresh "$work\out"; Settle
            Note 'Copy a folder of 5,000 small files' $tool (Copy-Tree $tool "$work\tree" $to)
            Check ((Count "$to\tree") -eq $Small) "$tool copy"
            if ($r -eq 0) { Check ([Bench]::Digest("$to\tree") -eq $tree_sum) "$tool copied other data" }

            $null = Fresh "$work\out"

            if ($other -and $r -lt 3) {
                $null = Invoke-Line 'robocopy.exe' "`"$work\tree`" `"$work\moving`" /E /NFL /NDL /NJH /NJS /NP" 8
                $to = Fresh "$other\out"; Settle
                Note 'Move a folder of 5,000 small files to another drive' $tool (Move-Tree $tool "$work\moving" $to)
                Check ((Count "$to\moving") -eq $Small -and -not (Test-Path "$work\moving")) "$tool move to another drive"
                if ($r -eq 0) { Check ([Bench]::Digest("$to\moving") -eq $tree_sum) "$tool moved other data" }
                $null = Fresh "$other\out"
            }

            $to = Fresh "$work\out"
            $paths = [IO.Directory]::GetFiles("$work\flat")
            if ($tool -eq 'Nabu') { $time = Invoke-Plan 'move' $paths $to }
            elseif ($tool -eq 'File Explorer') { Settle; $time = [Bench]::Explorer('move', $paths, $to) }
            else { Settle; $time = Invoke-Line 'cmd.exe' "/d /c move /y `"$work\flat\*`" `"$to`"" }
            Note 'Move 5,000 files' $tool $time
            Check ((Count $to) -eq $Small -and (Count "$work\flat") -eq 0) "$tool move"
            if ($tool -eq 'Nabu') {
                Settle
                Note 'Undo that move' $tool (Invoke-Nabu 'undo')
            } else {
                [IO.Directory]::Delete("$work\flat")
                [IO.Directory]::Move($to, "$work\flat")
            }
            Check ((Count "$work\flat") -eq $Small) "$tool move back"
            if ($r -eq 0) { Check ([Bench]::Digest("$work\flat") -eq $flat_sum) "$tool changed files" }

            if ($tool -ne 'Command line') { Test-Trash $tool "$work\few" 500 '500' }
        }
    }

    foreach ($folder in $work, $other) { if ($folder) { $null = Invoke-Nabu "share `"$folder`" --level auto" } }
    # From a copy, because Windows starts a program faster when the same file is running already.
    Copy-Item $Nabu "$work\running.exe"
    [Bench]::Serve("$work\running.exe", $state)
    if ($other) { Copy-Item $big "$other\wake.bin"; Start-Sleep 5; Remove-Item "$other\wake.bin" }
    $running = $tools + 'Nabu, running'
    Write-Host 'Copy a 1 GiB file, in more rounds because the time varies'
    for ($r = 0; $r -lt 3 * $Rounds; $r++) {
        foreach ($place in $work, $other) {
            if (-not $place) { continue }
            $job = if ($place -eq $work) { 'Copy a 1 GiB file, same drive' } else { 'Copy a 1 GiB file to another drive' }
            for ($k = 0; $k -lt 4; $k++) {
                $tool = $running[($r + $k) % 4]
                $to = Fresh "$place\out"; Settle
                Note $job $tool (Copy-Big $tool $to)
                if ($r -eq 0) { Check ((Get-FileHash "$to\big.bin").Hash -eq $big_sum) "$tool big copy" }
                $null = Fresh "$place\out"
            }
        }
        $start = [Bench]::Run($Nabu, '--version', $state, 1, $limit)
        Note 'Start and stop, which each Nabu time but the running one includes' 'Nabu' $start
    }

    [Bench]::StopServing()

    Write-Host 'Trash 5,000 files, once'
    Test-Trash 'File Explorer' "$work\flat" $Small '5,000'
    Test-Trash 'Nabu' "$work\flat" $Small '5,000'

    if (-not $NoWindows) {
        Write-Host 'Opening windows'
        $explorer = [Bench]::Windows('CabinetWClass').Count -eq 0
        if (-not $explorer) { $notes += 'File Explorer window not measured, because one was open' }
        $private = 0.0
        foreach ($r in 1..$Rounds) {
            foreach ($folder in 'few', 'many') {
                $label = if ($folder -eq 'few') { '500' } else { '10,000' }
                $time = [Bench]::Window($Nabu, "open `"$work\$folder`"", $state, 'NabuFilesWindow', [ref]$private)
                if ($time -ge 0) { Note "Show a window, folder of $label files" 'Nabu' $time; $memory['Nabu window, private'] = [math]::Round($private, 1) }
                else { $notes += 'Nabu window did not appear' }
                if ($explorer) {
                    $time = [Bench]::Window('explorer.exe', "`"$work\$folder`"", $null, 'CabinetWClass', [ref]$private)
                    if ($time -ge 0) { Note "Show a window, folder of $label files" 'File Explorer' $time; $memory['File Explorer process, private'] = [math]::Round($private, 1) }
                    else { $notes += 'File Explorer window did not appear'; $explorer = $false }
                }
            }
        }
    }
} finally {
    [Bench]::StopServing()
    $taken = [Bench]::TakeOutOfBin($bin, $work)
    if ($taken) { Write-Host "took $taken left test files out of the Recycle Bin" }
    Start-Sleep 1
    foreach ($folder in $work, $other) { if ($folder) { Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction Continue } }

    $os = Get-CimInstance Win32_OperatingSystem
    $battery = Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | Select-Object -First 1
    $defender = try { [string](Get-MpComputerStatus).RealTimeProtectionEnabled } catch { 'unknown' }
    $disks = try { (Get-PhysicalDisk | ForEach-Object { "$($_.MediaType) $($_.BusType)" }) -join ', ' } catch { '' }
    [ordered]@{
        results = $results
        memory_mb = $memory
        machine = [ordered]@{
            cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
            system = "$($os.Caption) $($os.Version)"
            memory_gb = [math]::Round($os.TotalVisibleMemorySize / 1MB)
            drive = (New-Object IO.DriveInfo $home_drive).DriveFormat
            other_drive = if ($second) { $second.DriveFormat } else { '' }
            disks = $disks
            defender = $defender
            on_battery = if ($battery) { $battery.BatteryStatus -eq 1 } else { $false }
        }
        versions = [ordered]@{ 'Nabu' = "$(& $Nabu --version)" }
        date = Get-Date -Format 'yyyy-MM-dd'
        notes = $notes
    } | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 $Out
    Write-Host "Results are in $Out"
}
