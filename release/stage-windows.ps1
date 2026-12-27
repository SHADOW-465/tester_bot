# Stages qa-vX.Y.Z-win-x64 (docs/specs/release-pipeline.md, criteria 1.1) from a built qa.exe.
# Usage: pwsh release/stage-windows.ps1 -Version 0.1.0 -Out dist
param(
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$stage = Join-Path $repo "$Out\qa-v$Version-win-x64"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
$app = Join-Path $stage 'app'
New-Item -ItemType Directory -Force -Path (Join-Path $app 'services\playwright-runner') | Out-Null

Copy-Item (Join-Path $repo 'target\release\qa.exe'), (Join-Path $repo 'target\release\qa-app.exe'), (Join-Path $repo 'release\qa.ico') $stage
# The official, signed node.exe, unchanged
Copy-Item (Get-Command node).Source (Join-Path $stage 'node.exe')

# The browser sidecar and its production dependencies
Copy-Item (Join-Path $repo 'services\playwright-runner\main.ts') (Join-Path $app 'services\playwright-runner')
Copy-Item (Join-Path $repo 'package.json'), (Join-Path $repo 'package-lock.json') $app
Push-Location $app
npm ci --omit=dev
if ($LASTEXITCODE -ne 0) { throw 'npm ci --omit=dev failed' }
Pop-Location

# Read-only copies of what qa.exe also has built in, so users can see and override them
Copy-Item (Join-Path $repo 'rules') (Join-Path $stage 'rules') -Recurse
Copy-Item (Join-Path $repo 'templates') (Join-Path $stage 'templates') -Recurse
Copy-Item (Join-Path $repo 'crates\qa-agents\roles') (Join-Path $stage 'roles') -Recurse
foreach ($notice in 'LICENSE', 'THIRD_PARTY_NOTICES', 'THIRD_PARTY_NOTICES.md', 'README.md') {
  if (Test-Path (Join-Path $repo $notice)) { Copy-Item (Join-Path $repo $notice) $stage }
}
Copy-Item (Join-Path $repo 'install.ps1') $stage

# Launcher: clears NODE_OPTIONS (plan_v3 section 10)
$launcher = @('@echo off', 'setlocal', 'set "NODE_OPTIONS="', '"%~dp0qa.exe" %*') -join "`r`n"
Set-Content -Path (Join-Path $stage 'qa.cmd') -Value $launcher -Encoding ascii
Write-Host "Staged $stage"
