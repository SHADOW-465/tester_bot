# Builds qa-research-vX.Y.Z-win-x64.zip (docs/specs/camoufox-release.md, criteria 1.1 to 1.7).
# Usage: pwsh release/build-research.ps1 -Version 0.1.0 -Out dist
param(
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$lock = Get-Content (Join-Path $PSScriptRoot 'camoufox.lock.json') -Raw | ConvertFrom-Json
$work = Join-Path $env:RUNNER_TEMP 'qa-research-build'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
$stage = Join-Path $work "qa-research-v$Version-win-x64"
New-Item -ItemType Directory -Force -Path $stage, $Out | Out-Null

# 1. camofox-browser at the pinned commit, production dependencies only, no install scripts
#    (its postinstall would download Camoufox; we ship the pinned one instead)
$src = Join-Path $work 'camofox-src'
git clone --quiet $lock.camofox_browser.repo $src
if ($LASTEXITCODE -ne 0) { throw 'git clone failed' }
git -C $src checkout --quiet $lock.camofox_browser.commit
if ($LASTEXITCODE -ne 0) { throw 'git checkout failed' }
Push-Location $src
npm ci --omit=dev --ignore-scripts
if ($LASTEXITCODE -ne 0) { throw 'npm ci failed' }
Pop-Location
Remove-Item (Join-Path $src '.git') -Recurse -Force
Move-Item $src (Join-Path $stage 'camofox')

# 2. Camoufox, checked against the pinned SHA-256 before anything is unpacked
$zip = Join-Path $work 'camoufox.zip'
Invoke-WebRequest -Uri $lock.camoufox.url -OutFile $zip -UseBasicParsing
$got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($got -ne $lock.camoufox.sha256) { throw "Camoufox zip SHA-256 is $got, expected $($lock.camoufox.sha256)" }
$cam = Join-Path $stage 'camoufox'
7z x $zip "-o$cam" -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw '7z extract failed' }
Remove-Item $zip -Force
if (-not (Test-Path (Join-Path $cam 'camoufox.exe'))) {
  $inner = Get-ChildItem $cam -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'camoufox.exe') } | Select-Object -First 1
  if (-not $inner) { throw 'camoufox.exe not found in the Camoufox zip' }
  Get-ChildItem $inner.FullName -Force | Move-Item -Destination $cam
  Remove-Item $inner.FullName -Recurse -Force
}

# camofox-browser starts Camoufox from its own cache folder and refuses a folder without these two.
# The Windows zip has neither: version.json is what camofox's Dockerfile writes, and fontconfig is
# only checked for, never read, on Windows. A file inside keeps the folder in the ZIP and manifest.
$ver, $rel = $lock.camoufox.version -split '-', 2
Set-Content (Join-Path $cam 'version.json') ('{"version":"' + $ver + '","release":"' + $rel + '"}') -Encoding ascii -NoNewline
New-Item -ItemType Directory -Force -Path (Join-Path $cam 'fontconfig') | Out-Null
Set-Content (Join-Path $cam 'fontconfig\README.txt') 'Placeholder: camofox-browser checks that this folder exists. Camoufox does not read it on Windows.' -Encoding ascii

# 3. Licences
$lic = Join-Path $stage 'LICENSES'
New-Item -ItemType Directory -Force -Path $lic | Out-Null
Copy-Item (Join-Path $stage 'camofox\LICENSE') (Join-Path $lic 'camofox-browser-MIT.txt')
$mpl = Join-Path $cam 'LICENSE'
if (Test-Path $mpl) { Copy-Item $mpl (Join-Path $lic 'camoufox-MPL-2.0.txt') }
else { Set-Content (Join-Path $lic 'camoufox-MPL-2.0.txt') "Camoufox is licensed under MPL-2.0. Source: https://github.com/daijro/camoufox" }

# 4. research.json: every file and its SHA-256
$root = (Resolve-Path $stage).Path.TrimEnd('\') + '\'
$files = Get-ChildItem $stage -Recurse -File | ForEach-Object {
  [pscustomobject]@{
    path   = $_.FullName.Substring($root.Length).Replace('\', '/')
    sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    size   = $_.Length
  }
}
$camofoxVersion = $lock.camofox_browser.tag.TrimStart('v')
$manifest = [ordered]@{
  camofox_version  = $camofoxVersion
  camoufox_version = $lock.camoufox.version
  unpacked_bytes   = [int64]($files | Measure-Object -Property size -Sum).Sum
  files            = @($files | ForEach-Object { [ordered]@{ path = $_.path; sha256 = $_.sha256 } })
}
$manifest | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $stage 'research.json') -Encoding utf8NoBOM

# 5. Zip with 7-Zip (Compress-Archive cannot do files this big), then enforce the 2 GiB release-file limit
$zipOut = Join-Path (Resolve-Path $Out).Path "qa-research-v$Version-win-x64.zip"
if (Test-Path $zipOut) { Remove-Item $zipOut -Force }
Push-Location $stage
7z a -tzip -mx=3 $zipOut '*' | Out-Null
if ($LASTEXITCODE -ne 0) { throw '7z zip failed' }
Pop-Location
$size = (Get-Item $zipOut).Length
Write-Host "Research ZIP: $zipOut ($([math]::Round($size/1MB)) MB, $($files.Count) files)"
if ($size -ge 2GB) { throw "The research ZIP is $size bytes, over GitHub's 2 GiB limit" }
