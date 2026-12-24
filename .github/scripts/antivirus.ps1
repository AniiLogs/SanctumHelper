# Turns Windows' own antivirus fully on (GitHub's machines have it off and every drive excluded), as it is on a player's
# PC: real-time and cloud protection. Then puts each program given in a fresh folder, the way aLogs unpacks it, reads it,
# scans it and starts it, and says what the antivirus did. Ends with an error when any was found or taken away.
param([Parameter(Mandatory)][string]$Folder, [switch]$ReportOnly)
$ErrorActionPreference = "Continue"
Set-Service WinDefend -StartupType Automatic -ErrorAction SilentlyContinue
Start-Service WinDefend -ErrorAction SilentlyContinue
Remove-MpPreference -ExclusionPath (Get-MpPreference).ExclusionPath -ErrorAction SilentlyContinue
Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableBlockAtFirstSeen $false `
  -DisableIOAVProtection $false -DisableScriptScanning $false -DisableArchiveScanning $false -MAPSReporting Advanced `
  -SubmitSamplesConsent SendSafeSamples -PUAProtection Enabled -CloudBlockLevel High
$mp = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform" -Directory | Where-Object { Test-Path "$($_.FullName)\MpCmdRun.exe" } |
  Sort-Object Name | Select-Object -Last 1 | ForEach-Object { "$($_.FullName)\MpCmdRun.exe" }
if (-not $mp) { $mp = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" }
& $mp -SignatureUpdate | Select-Object -Last 2
& $mp -ValidateMapsConnection | Select-Object -Last 2
Start-Sleep 5
Get-MpComputerStatus | Format-List AMRunningMode, RealTimeProtectionEnabled, BehaviorMonitorEnabled, AntivirusSignatureVersion, AMEngineVersion | Out-String | Write-Host

# is it really on? The standard harmless test text must be taken away
$test = "$env:TEMP\av-control.txt"
[IO.File]::WriteAllText($test, ('X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR-STANDARD' + '-ANTIVIRUS-TEST-FILE!$H+H*'))
Start-Sleep 5
try { $null = [IO.File]::ReadAllText($test); $on = $false } catch { $on = $true }
Write-Host "control (the standard test file) caught: $on"

$found = @()
$i = 0
foreach ($exe in Get-ChildItem $Folder -Filter *.bin | Sort-Object Name) {
  $i++
  $dir = "$env:LOCALAPPDATA\avtest\$i"; New-Item -ItemType Directory -Force $dir | Out-Null
  $to = "$dir\$(($exe.BaseName -split '@')[1])"
  $since = Get-Date
  $said = @()
  try { [IO.File]::WriteAllBytes($to, [IO.File]::ReadAllBytes($exe.FullName)); $null = [IO.File]::ReadAllBytes($to) } catch { $said += "write/read: $($_.Exception.InnerException.Message)" }
  $scan = (& $mp -Scan -ScanType 3 -File $to -DisableRemediation) -join " "
  if ($scan -notmatch "found no threats") { $said += "scan: $scan" }
  try {
    $p = Start-Process $to -ArgumentList "--hosted" -PassThru -WindowStyle Hidden -ErrorAction Stop
    Start-Sleep 25
    if (-not $p.HasExited) { $p.Kill() }
  } catch { $said += "start: $($_.Exception.Message)" }
  Start-Sleep 5
  if (-not (Test-Path $to)) { $said += "the file was taken away" }
  $events = Get-WinEvent -FilterHashtable @{ LogName = "Microsoft-Windows-Windows Defender/Operational"; Id = 1006, 1015, 1116, 1117; StartTime = $since } -ErrorAction SilentlyContinue
  foreach ($e in $events) { $said += (($e.Message -split "`r?`n" | Where-Object { $_ -match "^\s*(Name|Severity|Path|Detection Type|Detection Source|Detection Origin|Action):" }) -join " ").Trim() }
  $line = "$($exe.BaseName): " + $(if ($said) { "FOUND`n    " + (($said | Select-Object -Unique) -join "`n    ") } else { "clean" })
  Write-Host $line
  "- ``$($exe.BaseName)``: $(if ($said) { '**found**' } else { 'clean' })" >> $env:GITHUB_STEP_SUMMARY
  if ($said) { $found += $exe.BaseName }
}
if (-not $on) { Write-Host "::warning::the antivirus didn't catch the control: this check says nothing"; exit 1 }
if ($found -and -not $ReportOnly) { Write-Host "::error::the antivirus takes $($found -join ', ')"; exit 1 }
