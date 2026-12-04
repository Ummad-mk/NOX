$ErrorActionPreference = 'Continue'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

$child = Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $here 'child.ps1'),'-Grandchild',(Join-Path $here 'grandchild.ps1')) -PassThru
Start-Sleep -Milliseconds 1500   # let child spawn grandchild

$childPid = $child.Id
$grand = Get-CimInstance Win32_Process -Filter "ParentProcessId=$childPid" | Select-Object -First 1
$grandPid = if ($grand) { $grand.ProcessId } else { $null }

Write-Host "child pid=$childPid"
Write-Host "grandchild pid=$grandPid"
Write-Host ("before kill: child_alive=" + [bool](Get-Process -Id $childPid -ErrorAction SilentlyContinue) + " grand_alive=" + [bool]($grandPid -and (Get-Process -Id $grandPid -ErrorAction SilentlyContinue)))

taskkill.exe /PID $childPid /T /F
Write-Host "taskkill EXIT=$LASTEXITCODE"

Start-Sleep -Milliseconds 1000
Write-Host ("after kill:  child_alive=" + [bool](Get-Process -Id $childPid -ErrorAction SilentlyContinue) + " grand_alive=" + [bool]($grandPid -and (Get-Process -Id $grandPid -ErrorAction SilentlyContinue)))
