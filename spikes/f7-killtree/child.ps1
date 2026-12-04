param([string]$Grandchild)
Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$Grandchild) | Out-Null
Start-Sleep -Seconds 300
