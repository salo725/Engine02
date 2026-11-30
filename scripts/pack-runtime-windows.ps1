# Packs a self-contained Windows QEMU runtime into <bundle>\runtime\qemu
# using the MSYS2 environment preinstalled on GitHub windows runners.
# Copies qemu-system-x86_64.exe, qemu-img.exe, every DLL dependency
# (walked with ntldd -R) and the QEMU data files (BIOS, keymaps).
param([Parameter(Mandatory=$true)][string]$Bundle)

$ErrorActionPreference = "Stop"
$RT = Join-Path $Bundle "runtime\qemu"
New-Item -ItemType Directory -Force -Path "$RT", "$Bundle\image", "$Bundle\tools" | Out-Null

Write-Host "[pack-runtime-windows] installing qemu via msys2 pacman"
& C:\msys64\usr\bin\bash.exe -lc "pacman -Sy --noconfirm --needed mingw-w64-x86_64-qemu mingw-w64-x86_64-ntldd" 2>&1 | Select-Object -Last 3
if ($LASTEXITCODE -ne 0) { throw "pacman install failed" }

$MINGW = "C:\msys64\mingw64\bin"
$SHARE = "C:\msys64\mingw64\share\qemu"

Write-Host "[pack-runtime-windows] walking DLL dependencies"
$exes = @("qemu-system-x86_64.exe", "qemu-img.exe")
$deps = New-Object System.Collections.Generic.HashSet[string]
foreach ($exe in $exes) {
  $out = & C:\msys64\usr\bin\bash.exe -lc "ntldd -R '/mingw64/bin/$exe'" 2>$null
  foreach ($line in $out) {
    if ($line -match '=>\s+(\S+\.dll)') {
      $p = $Matches[1] -replace '/', '\'
      if ($p -like 'C:\msys64\mingw64\*') {
        [void]$deps.Add($p)
      } elseif ($p -like '\mingw64\*') {
        [void]$deps.Add(('C:\msys64' + $p))
      }
    }
  }
}
foreach ($exe in $exes) { Copy-Item "$MINGW\$exe" "$RT\" }
foreach ($d in $deps) {
  Write-Host "  dep: $d"
  Copy-Item $d "$RT\"
}

Write-Host "[pack-runtime-windows] copying QEMU data files"
if (Test-Path $SHARE) {
  Copy-Item $SHARE "$RT\share" -Recurse -Force
}

Write-Host "[pack-runtime-windows] verifying"
& "$RT\qemu-img.exe" --version
Write-Host "[pack-runtime-windows] OK: $RT (files: $((Get-ChildItem $RT).Count))"
