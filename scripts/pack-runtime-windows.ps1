# Packs a self-contained Windows QEMU runtime into <bundle>\runtime\qemu
# from the official Weilnetz QEMU build (NSIS installer, silent /S install),
# then copies the install tree into the bundle. The layout produced is flat:
#   runtime\qemu\qemu-system-x86_64.exe
#   runtime\qemu\qemu-img.exe (+ all DLLs)
#   runtime\qemu\share\qemu\ (BIOS, keymaps, icons)
# which engine2-core::Bundle detects out of the box.
param([Parameter(Mandatory=$true)][string]$Bundle)

$ErrorActionPreference = "Stop"
$RT = Join-Path $Bundle "runtime\qemu"
New-Item -ItemType Directory -Force -Path "$RT", "$Bundle\image", "$Bundle\tools" | Out-Null

Write-Host "[pack-runtime-windows] resolving latest QEMU Windows installer"
$page = Invoke-WebRequest -Uri "https://qemu.weilnetz.de/x86_64/" -UseBasicParsing
$exe = ($page.Links | Where-Object { $_.href -match 'qemu.*w64-setup.*\.exe$' } |
        Select-Object -Last 1).href
if (-not $exe) {
  # Fallback: scrape the raw HTML (some PowerShell builds expose no .Links).
  if ($page.Content -match 'href="([^"]*qemu[^"]*w64-setup[^"]*\.exe)"') {
    $exe = $Matches[1]
  }
}
if (-not $exe) { throw "could not find a QEMU installer on qemu.weilnetz.de" }
if ($exe -match '^https?://') {
  $url = $exe
} else {
  $url = "https://qemu.weilnetz.de/x86_64/$exe"
}
Write-Host "  downloading $url"
Invoke-WebRequest -Uri $url -OutFile "$env:TEMP\qemu-setup.exe" -MaximumRedirection 10

Write-Host "[pack-runtime-windows] silent install"
$proc = Start-Process -FilePath "$env:TEMP\qemu-setup.exe" -ArgumentList "/S" -PassThru -Wait
if ($proc.ExitCode -ne 0) { throw "QEMU installer exit code $($proc.ExitCode)" }

$SRC = "C:\Program Files\qemu"
if (-not (Test-Path $SRC)) { $SRC = "C:\Program Files (x86)\qemu" }
if (-not (Test-Path "$SRC\qemu-system-x86_64.exe")) { throw "QEMU not found after install at $SRC" }

Write-Host "[pack-runtime-windows] copying runtime tree"
Copy-Item "$SRC\*" "$RT\" -Recurse -Force
# Trim the fat: docs and localization tables are not needed in the bundle.
foreach ($d in @("doc", "share\doc", "locale", "share\locale")) {
  $p = Join-Path $RT $d
  if (Test-Path $p) { Remove-Item $p -Recurse -Force }
}

Write-Host "[pack-runtime-windows] verifying"
& "$RT\qemu-system-x86_64.exe" --version
& "$RT\qemu-img.exe" --version
Write-Host "[pack-runtime-windows] OK: $RT (files: $((Get-ChildItem $RT).Count))"
