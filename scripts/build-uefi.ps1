param([switch]$SkipBiosBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
$oldImage = $env:ZI_BOOT_IMAGE
try {
    if (-not $SkipBiosBuild) {
        & "$PSScriptRoot/build.ps1"
        if ($LASTEXITCODE) { throw 'BIOS build failed' }
    }
    Remove-Item Env:ZI_BOOT_IMAGE -ErrorAction SilentlyContinue
    & cargo +1.99.0-x86_64-pc-windows-gnu rustc --manifest-path uefi-loader/Cargo.toml `
        --target x86_64-unknown-uefi --target-dir uefi-loader/target --release --locked `
        -- '-C' 'link-arg=/timestamp:0' '-C' 'link-arg=/debug:none'
    if ($LASTEXITCODE) { throw 'UEFI loader build failed' }
    & python scripts/pack-uefi.py
    if ($LASTEXITCODE) { throw 'Hybrid disk creation failed' }
    & python scripts/pack-iso.py
    if ($LASTEXITCODE) { throw 'UEFI ISO creation failed' }
} finally {
    if ($null -ne $oldImage) { $env:ZI_BOOT_IMAGE = $oldImage }
    else { Remove-Item Env:ZI_BOOT_IMAGE -ErrorAction SilentlyContinue }
    Pop-Location
}
