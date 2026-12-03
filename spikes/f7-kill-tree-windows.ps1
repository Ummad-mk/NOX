# F7 spike (Windows, verified): kill a process tree (parent + children + grandchildren).
# Real run output recorded in docs/FACTS.md. `taskkill.exe /PID <pid> /T /F`.
$before = (Get-Process ping -ErrorAction SilentlyContinue).Count
$parent = Start-Process -FilePath cmd.exe -ArgumentList '/c','start /b ping -n 100 127.0.0.1 >nul & start /b ping -n 100 127.0.0.1 >nul & ping -n 100 127.0.0.1 >nul' -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 1
$pidv = $parent.Id
taskkill.exe /PID $pidv /T /F
Start-Sleep -Milliseconds 800
Write-Output "ping_total_after=$((Get-Process ping -ErrorAction SilentlyContinue).Count)  parent_alive=$(($null -ne (Get-Process -Id $pidv -ErrorAction SilentlyContinue)))"
