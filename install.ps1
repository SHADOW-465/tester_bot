# Installs qa for the current user. No admin rights needed.
# Usage (from the folder that holds the ZIP and checksums.txt):
#   powershell -ExecutionPolicy Bypass -File install.ps1 -Zip qa-v0.1.0-win-x64.zip
param([Parameter(Mandatory)][string]$Zip)
$ErrorActionPreference = 'Stop'
$zipPath = (Resolve-Path $Zip).Path
$dest = Join-Path $env:LOCALAPPDATA 'Programs\qa'
Write-Host "This will: check $zipPath against checksums.txt, unpack it to $dest, add that folder to your PATH, and run 'qa setup'."

$sums = Join-Path (Split-Path $zipPath) 'checksums.txt'
if (Test-Path $sums) {
  $name = Split-Path $zipPath -Leaf
  $line = Get-Content $sums | Where-Object { $_ -match [regex]::Escape($name) + '$' } | Select-Object -First 1
  if (-not $line) { throw "$name is not listed in checksums.txt" }
  $want = ($line -split '\s+')[0].ToLowerInvariant()
  $got = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($got -ne $want) { throw "SHA-256 of $name does not match checksums.txt" }
  Write-Host 'Checksum OK'
} else {
  Write-Warning 'No checksums.txt next to the ZIP, so the download was not checked.'
}

if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Expand-Archive -Path $zipPath -DestinationPath $dest
$user = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($user -split ';') -notcontains $dest) {
  [Environment]::SetEnvironmentVariable('Path', ($user.TrimEnd(';') + ';' + $dest), 'User')
  Write-Host "Added $dest to your PATH. Open a new terminal to use 'qa'."
}
& (Join-Path $dest 'qa.exe') setup
if ($LASTEXITCODE -ne 0) { throw "qa setup failed with exit code $LASTEXITCODE" }
Write-Host "Done. Try: qa doctor   or   qa app"
