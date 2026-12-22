# Checks that the exe needs no DLL that a clean Windows lacks, such as the Visual C++ runtime
# (VCRUNTIME140.dll): every DLL it imports, directly or delay-loaded, must be Windows' own. A
# start on the runner would not show one that is not, since Visual Studio has installed the
# runtime there. The installer carries the same exe, so this covers the installed app too.
param(
    [Parameter(Mandatory)] [string] $Exe
)
$ErrorActionPreference = 'Stop'

# Whether a DLL is part of Windows: an API set, a name Windows itself resolves, or a file in
# System32 whose version information names Windows as its product. The Visual C++ runtime, which
# its redistributable puts in System32 too, names Visual Studio.
function Test-WindowsDll([string] $Name) {
    if ($Name -like 'api-ms-win-*') { return $true }
    $file = Join-Path ([Environment]::SystemDirectory) $Name
    if (-not (Test-Path $file)) { return $false }
    (Get-Item $file).VersionInfo.ProductName -like '*Windows*Operating System*'
}

if (Test-WindowsDll 'vcruntime140.dll') {
    throw 'The check takes the Visual C++ runtime for a part of Windows, so it would miss it'
}

# dumpbin comes with Visual Studio's linker, which the build needs anyway.
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -Last 1
if (-not $dumpbin) { throw 'dumpbin.exe was not found' }
$listing = & $dumpbin /nologo /dependents $Exe
if ($LASTEXITCODE -ne 0) { throw "dumpbin ended with $LASTEXITCODE`: $($listing -join "`n")" }

$dlls = @($listing | Select-String '^\s+(\S+\.dll)\s*$' | ForEach-Object { $_.Matches[0].Groups[1].Value })
if ($dlls.Count -eq 0) { throw "dumpbin listed no DLL for $Exe`: $($listing -join "`n")" }

$foreign = @()
foreach ($dll in $dlls) {
    if (Test-WindowsDll $dll) {
        Write-Host "ok: $dll"
    } else {
        Write-Host "FAILED: $dll is not part of Windows"
        $foreign += $dll
    }
}
if ($foreign.Count -gt 0) {
    throw "Imports check failed: $Exe needs $($foreign -join ', '), which a clean Windows can lack"
}
Write-Host "== Imports check passed: $($dlls.Count) DLLs, all part of Windows"
