# Is the program just built taken for something harmful? Windows' own antivirus is turned fully on (GitHub's machines have
# it off and every drive excluded), as it is on a player's PC: real-time and cloud protection, the newest definitions.
# The plug-in's download is then unpacked to a fresh folder the way aLogs unpacks it, its program read, scanned, and run
# for a while the way aLogs runs it (without the game). Ends with an error when the antivirus names or removes it. A pass is no promise: other antivirus
# programs judge for themselves, and Windows' own can change its mind about a file nobody has signed.
param([Parameter(Mandatory)][string]$Zip, [string]$Exe = "SanctumHelper.exe", [int]$Seconds = 60)
$ErrorActionPreference = "Continue"
Start-Service WinDefend -ErrorAction SilentlyContinue
Remove-MpPreference -ExclusionPath (Get-MpPreference).ExclusionPath -ErrorAction SilentlyContinue
Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableBlockAtFirstSeen $false `
  -DisableIOAVProtection $false -DisableScriptScanning $false -DisableArchiveScanning $false -MAPSReporting Advanced `
  -SubmitSamplesConsent SendSafeSamples -PUAProtection Enabled -CloudBlockLevel High
$mp = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform" -Directory -ErrorAction SilentlyContinue |
  Where-Object { Test-Path "$($_.FullName)\MpCmdRun.exe" } | Sort-Object Name | Select-Object -Last 1 | ForEach-Object { "$($_.FullName)\MpCmdRun.exe" }
if (-not $mp) { $mp = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" }
& $mp -SignatureUpdate | Select-Object -Last 1
& $mp -ValidateMapsConnection | Select-Object -Last 1
$status = Get-MpComputerStatus
Write-Host "real-time $($status.RealTimeProtectionEnabled), behaviour $($status.BehaviorMonitorEnabled), definitions $($status.AntivirusSignatureVersion)"

# is it really on? The standard harmless test file must be taken away
$test = "$env:TEMP\av-control.txt"
[IO.File]::WriteAllText($test, ('X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR-STANDARD' + '-ANTIVIRUS-TEST-FILE!$H+H*'))
Start-Sleep 5
try { $null = [IO.File]::ReadAllText($test); $on = $false } catch { $on = $true }
if (-not $on) { Write-Host "::warning::the antivirus isn't on here (it left the standard test file alone): the program wasn't checked"; exit 0 }

$dir = "$env:LOCALAPPDATA\aLogs-antivirus"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
$to = Join-Path $dir $Exe
$said = @()
try { [IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path $Zip), $dir); $null = [IO.File]::ReadAllBytes($to) } catch { $said += "unpacked: $($_.Exception.InnerException.Message)" }
$env:SANCTUM_DIR = "$dir-data"   # its settings and its log
$scan = (& $mp -Scan -ScanType 3 -File $to -DisableRemediation) -join " "
if ($scan -notmatch "found no threats") { $said += "scanned: $scan" }
try {
  $p = Start-Process $to -ArgumentList "--hosted", "--parent", $PID -PassThru -WindowStyle Hidden -ErrorAction Stop
  $null = $p.Handle
  if ($p.WaitForExit($Seconds * 1000)) { Write-Host "::warning::it ended by itself after $([int]($p.ExitTime - $p.StartTime).TotalSeconds) s (exit code $($p.ExitCode)): what it does while it runs was hardly checked" }
  else { $p.Kill(); Write-Host "it ran $Seconds s, until it was stopped" }
} catch { $said += "started: $($_.Exception.Message)" }
Get-Content "$env:SANCTUM_DIR\log.txt" -Tail 6 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  log: $_" }
Start-Sleep 5
if (-not (Test-Path $to)) { $said += "the file was removed" }
$said += Get-WinEvent -FilterHashtable @{ LogName = "Microsoft-Windows-Windows Defender/Operational"; Id = 1006, 1015, 1116, 1117 } -ErrorAction SilentlyContinue |
  Where-Object { $_.Message -notmatch "EICAR" } |
  ForEach-Object { (($_.Message -split "`r?`n" | Where-Object { $_ -match "^\s*(Name|Severity|Path|Detection Type|Detection Source|Action):" }) -join " ").Trim() }
if ($said) {
  $said | Select-Object -Unique | ForEach-Object { Write-Host "  $_" }
  Write-Host "::error::Windows' antivirus takes $Exe for something harmful"
  exit 1
}
Write-Host "Windows' antivirus has nothing against $Exe"
