# Checks that Infodock never keeps Windows from locking a drive, as Windows locks a volume before
# it removes or ejects it, with the release exe on the runner. A 64 MB VHD is attached as a fixed
# NTFS drive, with an item in its Recycle Bin. For each layout below, the app starts, and the
# script locks and unlocks the drive (FSCTL_LOCK_VOLUME, FSCTL_UNLOCK_VOLUME) as fast as it can for
# a minute: a reading that has the drive open when a lock comes makes the lock fail, as it makes a
# removal fail, and readings hold a drive only for a moment, so only a tight loop catches one.
#
# Any program that has the drive open at that moment makes the lock fail, though, and Windows' own
# services (Windows Security, the Diagnostic Policy Service) open every drive now and then: without
# Infodock, a few locks in 100,000 fail on the runner, most of them with nobody the trace below
# shows. So the loop runs under a trace of the files opened, and a lock that failed is Infodock's
# when Infodock had something open on the drive while the lock ran, or when its log does not say
# that it let go of the drive for that lock with no reading left. The handle it watches the drive
# with has no access, so it does not go through the file system and is not in the trace: the log is
# what tells of it. A lock that failed otherwise is listed with the programs that had the drive
# open, and passes, but ten failed locks under one layout end its loop and fail it, whoever held the
# drive. Without the app the drive locks, and with a file the script holds open the lock fails and
# the trace names the script, so the check can see a holder.
#
# The app's log must also say, under each layout, that it watched the drive again after an unlock,
# and its last line of letting go of the drive or watching it again must be a watch-again: a drive
# let go of and never watched again is read no more, so every lock would take while its Recycle Bin
# goes uncounted, its space reads as absent and the drive list keeps its last listing. The app's log
# lines about drives are kept. Runs after the Show desktop check and before the installer check,
# which removes the config; the config found is put back at the end.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $OutDir,
    # Fail the step when a check fails; without it they are warnings.
    [switch] $Enforce,
    # How long each layout's loop runs.
    [int] $Seconds = 60
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Add-Type @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

public static class DriveLock {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(SafeFileHandle device, uint code, IntPtr input, uint inputSize, IntPtr output, uint outputSize, out uint returned, IntPtr overlapped);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern uint QueryDosDeviceW(string name, StringBuilder path, uint size);

    const uint GENERIC_READ = 0x80000000, GENERIC_WRITE = 0x40000000;
    const uint FILE_SHARE_READ = 1, FILE_SHARE_WRITE = 2, OPEN_EXISTING = 3;
    const uint FSCTL_LOCK_VOLUME = 0x00090018, FSCTL_UNLOCK_VOLUME = 0x0009001C;

    // Locks drive `letter` and unlocks it again: 0 when the lock took, else the Windows error.
    public static int LockOnce(string letter) {
        using (var volume = CreateFileW(@"\\.\" + letter + ":", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, IntPtr.Zero, OPEN_EXISTING, 0, IntPtr.Zero)) {
            if (volume.IsInvalid) return Marshal.GetLastWin32Error();
            uint returned;
            if (!DeviceIoControl(volume, FSCTL_LOCK_VOLUME, IntPtr.Zero, 0, IntPtr.Zero, 0, out returned, IntPtr.Zero)) {
                return Marshal.GetLastWin32Error();
            }
            DeviceIoControl(volume, FSCTL_UNLOCK_VOLUME, IntPtr.Zero, 0, IntPtr.Zero, 0, out returned, IntPtr.Zero);
            return 0;
        }
    }

    // The device of drive `letter`, by which a trace names its files (\Device\HarddiskVolume5).
    public static string Device(string letter) {
        var path = new StringBuilder(260);
        if (QueryDosDeviceW(letter + ":", path, 260) == 0) throw new System.ComponentModel.Win32Exception();
        return path.ToString();
    }

    public sealed class Result {
        public int Tries;
        public double Seconds;
        // The lock that failed: its Windows error (0 when none did), and when it began and ended.
        public int Error;
        public DateTime From, To;
    }

    // Locks and unlocks drive `letter` as fast as it can for `seconds`, or until a lock fails.
    public static Result Loop(string letter, double seconds) {
        var result = new Result();
        var clock = Stopwatch.StartNew();
        while (result.Error == 0 && clock.Elapsed.TotalSeconds < seconds) {
            result.From = DateTime.UtcNow;
            result.Error = LockOnce(letter);
            result.To = DateTime.UtcNow;
            result.Tries++;
        }
        result.Seconds = clock.Elapsed.TotalSeconds;
        return result;
    }

    // Something a process had open on the drive while a lock of it ran, and when, in ms before
    // the lock failed (closed at 0: still open then).
    public sealed class Open {
        public int Process;
        public string Path;
        public double Opened, Closed;
        internal long From, To;
    }

    // What was open on `device` while the lock that failed ran, the last closed first, from a trace
    // of Microsoft-Windows-Kernel-File as tracerpt writes it (CSV): the trace of a loop of process
    // `locker` that ended with that lock. The locker's own handle of the volume is left out.
    //
    // The trace is a ring, whose oldest events are not all there: a lock may lack its end, and the
    // next request at the same address, a create that failed, looks like it. So only the last lock
    // of the trace counts.
    public static List<Open> OpenAtFailedLock(string csv, string device, int locker) {
        // Fields of the events used, from the "User Data" column on: a create (12, 30) has the
        // request, the file object and, as the 7th, the path; a cleanup (13), when the last handle
        // closes, the request and the file object; a file system control (23) also has its code as
        // the 6th; the end of a request (24) has the request and, as the 3rd, its status.
        var open = new Dictionary<string, Open>();
        var creates = new Dictionary<string, string>();
        var closed = new List<Open>();
        List<Open> last = null;
        string lockRequest = null, lockFile = null;
        int id = -1, process = -1, clock = -1, data = -1;
        foreach (var line in File.ReadLines(csv)) {
            var f = line.Split(',').Select(field => field.Trim()).ToArray();
            if (data < 0) {
                id = Array.IndexOf(f, "Event ID");
                process = Array.IndexOf(f, "PID");
                clock = Array.IndexOf(f, "Clock-Time");
                data = Array.IndexOf(f, "User Data");
                if (data >= 0 && (id < 0 || process < 0 || clock < 0)) throw new InvalidDataException("the trace has other columns: " + line);
                continue;
            }
            if (f.Length < data + 2) continue;
            string request = f[data], file = f[data + 1];
            long at = long.Parse(f[clock], CultureInfo.InvariantCulture);
            Open found;
            switch (f[id]) {
                case "12": case "30":
                    open.Remove(file);
                    creates.Remove(request);
                    if (f.Length < data + 7) break;
                    var path = string.Join(",", f.Skip(data + 6)).Trim('"');
                    if (!(path + "\\").StartsWith(device + "\\", StringComparison.OrdinalIgnoreCase)) break;
                    open[file] = new Open { Process = Convert.ToInt32(f[process], 16), Path = path.Substring(device.Length), From = at };
                    creates[request] = file;
                    break;
                case "13":
                    if (!open.TryGetValue(file, out found)) break;
                    open.Remove(file);
                    found.To = at;
                    closed.Add(found);
                    break;
                case "23":
                    if (f.Length < data + 6 || f[data + 5] != FSCTL_LOCK_VOLUME.ToString(CultureInfo.InvariantCulture) || Convert.ToInt32(f[process], 16) != locker) break;
                    last = null;
                    lockRequest = request;
                    lockFile = file;
                    // Closed before this lock, so none of its business.
                    closed.Clear();
                    break;
                case "24":
                    if (f.Length < data + 3) break;
                    bool failed = f[data + 2] != "0x0";
                    string created;
                    if (creates.TryGetValue(request, out created)) {
                        creates.Remove(request);
                        if (failed) open.Remove(created);
                    }
                    if (request != lockRequest) break;
                    lockRequest = null;
                    if (!failed) {
                        // The lock took, so nothing was open: what is left lacks its cleanup, lost
                        // from the trace. A create still waiting for its end is not.
                        foreach (var stale in open.Keys.Except(creates.Values).ToList()) open.Remove(stale);
                        break;
                    }
                    open.Remove(lockFile);
                    foreach (var still in open.Values) still.To = at;
                    last = closed.Concat(open.Values).OrderByDescending(o => o.To).ToList();
                    foreach (var o in last) {
                        o.Opened = (at - o.From) / 1e4;
                        o.Closed = (at - o.To) / 1e4;
                    }
                    break;
            }
        }
        if (last == null) throw new InvalidDataException("the last lock in the trace did not fail");
        return last;
    }
}
'@
Add-Type -AssemblyName Microsoft.VisualBasic

$LogDir = Join-Path $env:LOCALAPPDATA 'app.infodock.desktop\logs'
function Get-LogLines {
    if (-not (Test-Path $LogDir)) { return @() }
    @(Get-ChildItem $LogDir -Filter 'infodock*.log' | Sort-Object Name | Get-Content)
}

function Get-ErrorText([int] $Code) {
    "$Code ($([System.ComponentModel.Win32Exception]::new($Code).Message))"
}

$results = [System.Collections.Generic.List[object]]::new()
$records = [System.Collections.Generic.List[string]]::new()
function Add-Result([string] $Name, [bool] $Passed, [string] $Detail = '') {
    $line = "$Name -> $(if ($Passed) { 'passed' } else { 'FAILED' })$(if ($Detail) { ": $Detail" })"
    Write-Host $line
    $records.Add($line)
    $results.Add([pscustomobject]@{ Name = $Name; Detail = $Detail; Passed = $Passed })
}

# Runs diskpart with `Commands`; its output goes to the record.
function Invoke-DiskPart([string[]] $Commands) {
    $script = Join-Path $OutDir 'diskpart.txt'
    $Commands | Set-Content -Encoding ascii $script
    $output = @(& diskpart.exe /s $script 2>&1)
    $output | Out-File -Append (Join-Path $OutDir 'diskpart.log')
    if ($LASTEXITCODE -ne 0) { throw "diskpart failed (exit code $LASTEXITCODE): $($output -join ' / ')" }
}

# Whether drive `Letter` locks within `Seconds`, trying every 200 ms.
function Wait-Lock([string] $Letter, [int] $Seconds) {
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        if ([DriveLock]::LockOnce($Letter) -eq 0) { return $true }
        Start-Sleep -Milliseconds 200
    } while ($clock.Elapsed.TotalSeconds -lt $Seconds)
    $false
}

# The app's lines among `Lines` that say it let go of drive `Letter` or watches it again.
function Select-Watch([object[]] $Lines, [string] $Letter) {
    @($Lines | Select-String -CaseSensitive -Pattern "let go of ${Letter}:|watching ${Letter}: again" | ForEach-Object Line)
}

$tempDir = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
$traceName = 'infodock-drive-check'
$traceFile = Join-Path $tempDir "$traceName.etl"
$traceText = Join-Path $tempDir "$traceName.csv"
$traceSummary = Join-Path $tempDir "$traceName.txt"

# Runs `logman` or `tracerpt` with `Arguments`.
function Invoke-TraceTool([string] $Tool, [string[]] $Arguments) {
    $output = @(& $Tool @Arguments 2>&1)
    if ($LASTEXITCODE -ne 0) { throw "$Tool $($Arguments[0]) failed (exit code $LASTEXITCODE): $($output -join ' / ')" }
}

# Stops the trace. `logman` fails to now and then, with an error about its provider, so it is asked
# again until the trace has stopped or is not there (PLA_E_DCS_NOT_FOUND).
function Stop-Trace {
    for ($try = 1; ; $try++) {
        try { Invoke-TraceTool logman.exe @('stop', $traceName, '-ets'); return } catch {
            if ($LASTEXITCODE -eq 0x80300002) { return }
            if ($try -eq 10) { throw }
            Start-Sleep -Milliseconds 200
        }
    }
}

# What process `Id` is called: a service host by its services.
function Get-ProcessLabel([int] $Id) {
    if ($Id -eq 4) { return 'System' }
    $process = Get-Process -Id $Id -ErrorAction SilentlyContinue
    if (-not $process) { return "process $Id" }
    $services = @(Get-CimInstance Win32_Service -Filter "ProcessId = $Id" -ErrorAction SilentlyContinue | ForEach-Object Name)
    if ($process.ProcessName -eq 'svchost' -and $services) { "svchost.exe ($($services -join ', '))" } else { "$($process.ProcessName).exe" }
}

# How many failed locks end a loop, each of which takes some ten seconds to look into, and fail its
# layout: the loop is cut short, and what a program has held open since before a trace is not in it,
# so failures this many may be Infodock's though no trace shows it.
$MaxFailures = 10

# Locks and unlocks drive `Letter` as fast as it can for `Seconds` under a trace of the files
# opened. The trace keeps only its last seconds, so a lock that fails stops it: what was open on the
# drive while that lock ran is read from it, and the loop goes on with a new trace.
function Invoke-LockLoop([string] $Letter, [double] $Seconds, [int] $Most = $MaxFailures) {
    $loop = [pscustomobject]@{ Tries = 0; Failures = [System.Collections.Generic.List[object]]::new() }
    $done = 0.0
    do {
        Remove-Item -Force $traceFile, $traceText, $traceSummary -ErrorAction SilentlyContinue
        # 0xE0: creates, the other file operations and how each ended. The buffers (128 to 256 of
        # 512 KB) are large, since with small ones a trace loses events, and with them a holder.
        Invoke-TraceTool logman.exe @('start', $traceName, '-ets', '-p', 'Microsoft-Windows-Kernel-File', '0xE0', '5', '-o', $traceFile, '-f', 'bincirc', '-max', '128', '-bs', '512', '-nb', '128', '256')
        try { $part = [DriveLock]::Loop($Letter, $Seconds - $done) } finally { Stop-Trace }
        $loop.Tries += $part.Tries
        $done += $part.Seconds
        if ($part.Error -eq 0) { break }
        Invoke-TraceTool tracerpt.exe @($traceFile, '-o', $traceText, '-of', 'CSV', '-summary', $traceSummary, '-y')
        $lost = if ((Get-Content -Raw $traceSummary) -match 'Events\s+Lost\s+(\d+)') { [int]$Matches[1] } else { throw "tracerpt's summary does not say how many events were lost" }
        $open = @([DriveLock]::OpenAtFailedLock($traceText, [DriveLock]::Device($Letter), $PID))
        # Named now, while the processes run.
        $names = @{}
        foreach ($id in $open.Process | Select-Object -Unique) { $names[$id] = Get-ProcessLabel $id }
        $loop.Failures.Add([pscustomobject]@{ At = [Math]::Round($done, 2); Error = $part.Error; From = $part.From; To = $part.To; Open = $open; Names = $names; Lost = $lost })
    } while ($done -lt $Seconds -and $loop.Failures.Count -lt $Most)
    $loop
}

# Whether the app's log `Lines` say that it let go of drive `Letter` for the lock `Failure`, with no
# reading of it left.
function Test-LetGo([object[]] $Lines, [string] $Letter, $Failure) {
    foreach ($line in $Lines) {
        if ($line -cnotmatch "^(\S+Z)\s.*let go of ${Letter}: for a lock$") { continue }
        $at = [DateTime]::Parse($Matches[1], [cultureinfo]::InvariantCulture, 'RoundtripKind')
        if ($at -ge $Failure.From -and $at -le $Failure.To) { return $true }
    }
    $false
}

# The lock `Failure` for the record: when, its error, and who had the drive open last.
function Format-Failure($Failure) {
    $last = [ordered]@{}
    foreach ($open in $Failure.Open) {
        $name = $Failure.Names[$open.Process]
        if ($last.Contains($name)) { continue }
        $last[$name] = "$name $(if ($open.Closed -eq 0) { 'still' } else { 'until {0:n1} ms before' -f $open.Closed })"
    }
    $last = @($last.Values | Select-Object -First 3)
    "at $($Failure.At) s, $($Failure.From.ToString('HH:mm:ss.fff', [cultureinfo]::InvariantCulture)), with error $(Get-ErrorText $Failure.Error); had it open: $(if ($last) { $last -join ', ' } else { 'nobody the trace shows' })$(if ($Failure.Lost) { " ($($Failure.Lost) events lost from the trace)" })"
}

$configDir = Join-Path $env:APPDATA 'app.infodock.desktop'
$config = Join-Path $configDir 'config.json'
$savedConfig = if (Test-Path $config) { Get-Content -Raw $config } else { $null }

# A config whose layout is `Sensors` (each a type and its props) on the left, default settings
# otherwise and the first run done.
function Write-Layout([object[]] $Sensors) {
    $index = 0
    $left = @($Sensors | ForEach-Object {
        $index++
        [ordered]@{ id = "s_drv0$index"; type = $_.Type; props = $_.Props }
    })
    $document = [ordered]@{
        schema = 1
        meta = [ordered]@{ firstRunDone = $true }
        layout = [ordered]@{ left = $left; center = @(); right = @() }
    }
    New-Item -ItemType Directory -Force -Path $configDir | Out-Null
    $document | ConvertTo-Json -Depth 10 | Set-Content -Encoding utf8NoBOM $config
}

$recycleBin = @{ Type = 'recycle-bin'; Props = @{ interval = 5 } }
$disk = @{ Type = 'disk'; Props = @{ drive = 'C:\' } }
$ejectUsb = @{ Type = 'eject-usb'; Props = @{} }
$diskMeter = @{ Type = 'disk-meter'; Props = @{ drive = 'C:\' } }
$layouts = @(
    @{ Name = 'a Recycle Bin read every 5 s'; Sensors = @($recycleBin) },
    @{ Name = 'a Disk for C: and Eject USB'; Sensors = @($disk, $ejectUsb) },
    @{ Name = 'a Recycle Bin, a Disk for C:, Eject USB and a Disk Meter for C:'; Sensors = @($recycleBin, $disk, $ejectUsb, $diskMeter) }
)

$vhd = Join-Path $tempDir 'infodock-drive-check.vhd'
$label = 'InfodockCheck'
$attached = $false
$app = $null
$start = Get-LogLines
$filter = $env:RUST_LOG
try {
    if (Test-Path $vhd) { Remove-Item -Force $vhd }
    Invoke-DiskPart @(
        "create vdisk file=`"$vhd`" maximum=64 type=expandable",
        "select vdisk file=`"$vhd`"",
        'attach vdisk',
        'convert mbr',
        'create partition primary',
        "format fs=ntfs quick label=$label",
        'assign'
    )
    $attached = $true
    $letter = $null
    for ($i = 0; $i -lt 50 -and -not $letter; $i++) {
        $found = Get-Volume -FileSystemLabel $label -ErrorAction SilentlyContinue | Where-Object DriveLetter | Select-Object -First 1
        if ($found) { $letter = [string]$found.DriveLetter } else { Start-Sleep -Milliseconds 200 }
    }
    if (-not $letter) { throw "the VHD's volume has no drive letter" }
    Write-Host "The VHD is drive ${letter}:"

    # An item in the drive's Recycle Bin, so reading the bin goes through it.
    $recycled = "${letter}:\recycled.txt"
    Set-Content -Path $recycled -Value 'Infodock drive check'
    [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($recycled, 'OnlyErrorDialogs', 'SendToRecycleBin')
    $binItems = @(Get-ChildItem -Force -Recurse -File -Path "${letter}:\`$Recycle.Bin" -ErrorAction SilentlyContinue).Count
    Add-Result "An item recycled on ${letter}:" ($binItems -gt 0) "$binItems files in its Recycle Bin"

    Add-Result 'Without Infodock, the drive locks within 10 s' (Wait-Lock $letter 10)
    # Again when a lock fails because of another program before the file is open.
    $seen = $false
    for ($try = 1; $try -le 5 -and -not $seen; $try++) {
        # Opened while the trace runs, as a reading's files are: a trace has no files opened before it.
        $hold = Start-ThreadJob -ArgumentList "${letter}:\held.txt" {
            param($path)
            Start-Sleep -Seconds 2
            # An open that comes while the drive is locked fails.
            for ($file = $null; -not $file;) { try { $file = [System.IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'ReadWrite') } catch { Start-Sleep -Milliseconds 5 } }
            Start-Sleep -Seconds 5
            $file.Dispose()
        }
        $loop = Invoke-LockLoop $letter 10 1
        Receive-Job -Wait -AutoRemoveJob $hold
        $failure = $loop.Failures | Select-Object -First 1
        $seen = [bool]$failure -and [bool]($failure.Open | Where-Object { $_.Process -eq $PID -and $_.Path -eq '\held.txt' })
    }
    Add-Result 'With a file the script holds open on the drive, its lock fails and the trace names the script' $seen $(if ($failure) { Format-Failure $failure } else { 'every lock took' })

    foreach ($layout in $layouts) {
        Write-Layout $layout.Sensors
        $before = Get-LogLines
        $env:RUST_LOG = 'info,infodock_lib::platform::windows::drives=debug'
        $app = Start-Process -FilePath $Exe -PassThru
        $env:RUST_LOG = $filter
        Start-Sleep -Seconds 10
        if ($app.HasExited) { throw "Infodock exited during start-up (code $($app.ExitCode))" }
        $loop = Invoke-LockLoop $letter $Seconds
        # The last unlock's watch-again may still be on its way: give it 10 s before the app quits.
        $clock = [System.Diagnostics.Stopwatch]::StartNew()
        do {
            $last = Select-Watch @(Get-LogLines | Select-Object -Skip $before.Count) $letter | Select-Object -Last 1
            if ($last -and $last.Contains("watching ${letter}: again")) { break }
            Start-Sleep -Milliseconds 200
        } while ($clock.Elapsed.TotalSeconds -lt 10)
        $appId = $app.Id
        & taskkill.exe /pid $app.Id | Out-Null
        if (-not $app.WaitForExit(10000)) { & taskkill.exe /f /t /pid $app.Id | Out-Null }
        $app = $null
        $logged = @(Get-LogLines | Select-Object -Skip $before.Count)
        $drives = @($logged | Select-String -CaseSensitive -Pattern "\b${letter}:")
        $failures = @($loop.Failures | ForEach-Object {
            $held = @($_.Open | Where-Object Process -eq $appId).Count -gt 0
            $letGo = Test-LetGo $logged $letter $_
            $_ | Add-Member -PassThru -NotePropertyName Ours -NotePropertyValue ($held -or -not $letGo)
        })
        $ours = @($failures | Where-Object Ours)
        $detail = "$($loop.Tries) tries, $($failures.Count) failed, $($ours.Count) of them because of Infodock"
        # Not when some are Infodock's: those fail the layout by themselves.
        if ($ours.Count -eq 0 -and $failures.Count -ge $MaxFailures) { $detail += '; too many failed to judge Infodock by the rest' }
        Add-Result "With $($layout.Name), Infodock holds up no lock" ($ours.Count -eq 0 -and $failures.Count -lt $MaxFailures) "$detail; $($drives.Count) log lines name ${letter}:"
        foreach ($failure in $failures) {
            $lines = @("   A lock failed$(if ($failure.Ours) { ' because of Infodock' }) $(Format-Failure $failure)")
            $lines += @($failure.Open | ForEach-Object { '      {0,7:n3} to {1:n3} ms before: {2} {3}' -f $_.Opened, $_.Closed, $failure.Names[$_.Process], "${letter}:$($_.Path)" })
            $lines | ForEach-Object { Write-Host $_; $records.Add($_) }
        }
        $watch = @(Select-Watch $logged $letter)
        $letGo = @($watch | Where-Object { $_.Contains("let go of ${letter}:") }).Count
        $unlocked = @($watch | Where-Object { $_.Contains("watching ${letter}: again: it was unlocked") }).Count
        $last = $watch | Select-Object -Last 1
        $watchedAtEnd = [bool]$last -and $last.Contains("watching ${letter}: again")
        $end = if (-not $last) { 'no such line' } elseif ($watchedAtEnd) { 'watched again' } else { 'let go of' }
        Add-Result "With $($layout.Name), the app lets go of ${letter}: and watches it again after an unlock" ($unlocked -gt 0 -and $watchedAtEnd) "let go of it $letGo times, watched it again $($watch.Count - $letGo) times ($unlocked after an unlock); the last line: $end"
        $first = @($drives | Select-Object -First 10 | ForEach-Object { "   $($_.Line)" })
        $first | ForEach-Object { Write-Host $_; $records.Add($_) }
        # Locks the script makes no more, so the drive must lock at once again.
        Wait-Lock $letter 10 | Out-Null
    }
} catch {
    Write-Warning "The drive release check could not finish: $_"
    $results.Add([pscustomobject]@{ Name = "The check ran ($_)"; Detail = ''; Passed = $false })
} finally {
    $env:RUST_LOG = $filter
    & logman.exe stop $traceName -ets 2>&1 | Out-Null
    if ($app -and -not $app.HasExited) { & taskkill.exe /f /t /pid $app.Id | Out-Null }
    if ($null -ne $savedConfig) {
        Set-Content -NoNewline -Encoding utf8NoBOM -Path $config -Value $savedConfig
    } elseif (Test-Path $config) {
        Remove-Item -Force $config
    }
    if ($attached) {
        try { Invoke-DiskPart @("select vdisk file=`"$vhd`"", 'detach vdisk') } catch { Write-Warning "$_" }
    }
    Remove-Item -Force $vhd, $traceFile, $traceText, $traceSummary -ErrorAction SilentlyContinue
    $records | Set-Content (Join-Path $OutDir 'steps.txt')
    @(Get-LogLines | Select-Object -Skip $start.Count) | Set-Content (Join-Path $OutDir 'drive-release-check.log')
}

$summary = @('### Drives released when Windows locks them', '', '| Step | Result |', '|---|---|')
$summary += $results | ForEach-Object { "| $($_.Name) | $(if ($_.Passed) { 'passed' } else { '**failed**' })$(if ($_.Detail) { ": $($_.Detail)" }) |" }
if ($env:GITHUB_STEP_SUMMARY) { $summary -join "`n" | Out-File -Append -Encoding utf8 $env:GITHUB_STEP_SUMMARY }
$summary -join "`n" | Write-Host

$failed = @($results | Where-Object { -not $_.Passed } | ForEach-Object { $_.Name })
if ($failed) {
    $message = 'Drive release checks failed: ' + ($failed -join '; ')
    if ($Enforce) { throw $message } else { Write-Warning $message }
}
