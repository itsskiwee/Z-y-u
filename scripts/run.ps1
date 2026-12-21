param([switch]$Build, [switch]$TemporaryData, [string]$Memory = '16M')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($Build) { & "$PSScriptRoot/build.ps1" }
$boot = Join-Path $root 'build/ziy-boot.img'
if (-not (Test-Path -LiteralPath $boot)) { throw 'Run scripts/build.ps1 first' }
$data = Join-Path $root 'local/ziy-data.img'
if (-not (Test-Path -LiteralPath $data)) {
    & python "$root/scripts/init-data.py" $data
    if ($LASTEXITCODE) { throw 'Data disk creation failed' }
}
$item = Get-Item -LiteralPath $data
if ($item.Length -ne 131072 -or $item.LinkType) { throw 'Invalid data disk' }
$qemu = 'C:/msys64/ucrt64/bin/qemu-system-i386.exe'
if (-not (Test-Path -LiteralPath $qemu)) { $qemu = (Get-Command qemu-system-i386.exe).Source }
$snapshot = if ($TemporaryData) { 'on' } else { 'off' }
# Use ASCII disk names for QEMU builds that cannot open Unicode Windows paths.
Push-Location -LiteralPath $root
try {
    & $qemu -machine pc -cpu 'qemu64,+rdrand' -m $Memory -vga std -boot c -serial stdio `
        -netdev 'user,id=net0' -device 'ne2k_isa,netdev=net0,iobase=0x300,irq=9' `
        -drive 'file=build/ziy-boot.img,format=raw,if=ide,index=0,snapshot=on' `
        -drive "file=local/ziy-data.img,format=raw,if=ide,index=1,snapshot=$snapshot"
    $result = $LASTEXITCODE
} finally { Pop-Location }
exit $result
