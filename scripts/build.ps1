$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    $nightly = 'nightly-2026-11-17-x86_64-pc-windows-gnu'
    $loaderToolchain = '1.99.0-x86_64-pc-windows-gnu'
    $oldFlags = $env:RUSTFLAGS
    $target = @(
        '-Zjson-target-spec', '-Zbuild-std=core,compiler_builtins',
        '-Zbuild-std-features=compiler-builtins-mem', '--release',
        '--target', 'vendor/aunivra/targets/i686-aunivra.json'
    )
    try {
        $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tvendor/aunivra/crates/tiny-kernel/linker.ld'
        & cargo "+$nightly" build @target -p aunivra-tiny-kernel --features graphics,init,ethernet
        if ($LASTEXITCODE) { throw 'Kernel build failed' }

        $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tcrates/ui/app.ld -C link-arg=--nmagic'
        $appTarget = @(
            '-Zjson-target-spec', '-Zbuild-std=core,alloc,compiler_builtins',
            '-Zbuild-std-features=compiler-builtins-mem', '--release',
            '--target', 'vendor/aunivra/targets/i686-aunivra.json'
        )
        & cargo "+$nightly" build @appTarget -p zi-desktop -p zi-apps -p zi-browser --bins
        if ($LASTEXITCODE) { throw 'Application build failed' }

        $env:RUSTFLAGS = '-C relocation-model=static -C link-arg=-Tvendor/aunivra/crates/tiny-loader/linker.ld'
        & cargo "+$loaderToolchain" build --release -p aunivra-tiny-loader --target x86_64-unknown-none
        if ($LASTEXITCODE) { throw 'Loader build failed' }
    } finally {
        if ($null -eq $oldFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue }
        else { $env:RUSTFLAGS = $oldFlags }
    }

    $targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    & python scripts/pack.py "$targetRoot/x86_64-unknown-none/release/aunivra-tiny-loader" `
        "$targetRoot/i686-aunivra/release/aunivra-tiny-kernel" "$targetRoot/i686-aunivra/release" 'build/ziy-boot.img'
    if ($LASTEXITCODE) { throw 'Disk packing failed' }
} finally {
    Pop-Location
}
