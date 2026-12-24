# Is the program just built taken for something harmful? Windows' own antivirus is turned fully on (GitHub's machines have
# it off and every drive excluded), as it is on a player's PC: real-time and cloud protection, the newest definitions.
# The program is then written to a fresh folder the way aLogs unpacks it, read, scanned, and run for a while the way
# aLogs runs it. Ends with an error when the antivirus names or removes it. A pass is no promise: other antivirus
# programs judge for themselves, and Windows' own can change its mind about a file nobody has signed.
param([Parameter(Mandatory)][string]$Exe, [int]$Seconds = 60)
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
New-Item -ItemType Directory -Force $dir | Out-Null
$to = Join-Path $dir (Split-Path $Exe -Leaf)
$said = @()
try { [IO.File]::WriteAllBytes($to, [IO.File]::ReadAllBytes($Exe)); $null = [IO.File]::ReadAllBytes($to) } catch { $said += "written: $($_.Exception.InnerException.Message)" }
$scan = (& $mp -Scan -ScanType 3 -File $to -DisableRemediation) -join " "
if ($scan -notmatch "found no threats") { $said += "scanned: $scan" }
try {
  $p = Start-Process $to -ArgumentList "--hosted", "--parent", $PID -PassThru -WindowStyle Hidden -ErrorAction Stop
  $null = $p.Handle
  if ($p.WaitForExit($Seconds * 1000)) { Write-Host "it ran $([int]($p.ExitTime - $p.StartTime).TotalSeconds) s and ended by itself (exit code $($p.ExitCode))" }
  else { $p.Kill(); Write-Host "it ran $Seconds s, until it was stopped" }
} catch { $said += "started: $($_.Exception.Message)" }
Start-Sleep 5
if (-not (Test-Path $to)) { $said += "the file was removed" }
$said += Get-WinEvent -FilterHashtable @{ LogName = "Microsoft-Windows-Windows Defender/Operational"; Id = 1006, 1015, 1116, 1117 } -ErrorAction SilentlyContinue |
  Where-Object { $_.Message -notmatch "EICAR" } |
  ForEach-Object { (($_.Message -split "`r?`n" | Where-Object { $_ -match "^\s*(Name|Severity|Path|Detection Type|Detection Source|Action):" }) -join " ").Trim() }
if ($said) {
  $said | Select-Object -Unique | ForEach-Object { Write-Host "  $_" }
  Write-Host "::error::Windows' antivirus takes $(Split-Path $Exe -Leaf) for something harmful"
  exit 1
}
Write-Host "Windows' antivirus has nothing against $(Split-Path $Exe -Leaf)"
