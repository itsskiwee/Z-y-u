param(
    [string]$AppElf,
    [switch]$Example,
    [switch]$ExampleFault,
    [switch]$StorageExample,
    [switch]$InferenceExample,
    [switch]$CrashTest
)
$ErrorActionPreference = 'Stop'
$selectionCount = [int][bool]$AppElf + [int]$Example.IsPresent + [int]$ExampleFault.IsPresent + [int]$StorageExample.IsPresent + [int]$InferenceExample.IsPresent
if ($selectionCount -gt 1) {
    throw 'Choose one application or example'
}
$root = Split-Path -Parent $PSScriptRoot
$toolchain = '1.99.0-x86_64-pc-windows-gnu'
$oldFlags = $env:RUSTFLAGS
$oldKernel = $env:ZI_NATIVE_KERNEL
$oldInit = $env:ZI_NATIVE_INIT
$oldApp = $env:ZI_NATIVE_APP
Push-Location -LiteralPath $root
try {
    $link = (Resolve-Path -LiteralPath 'native/kernel/linker.ld').Path
    $env:RUSTFLAGS = '-C relocation-model=pic -C no-redzone=yes'
    $initLink = (Resolve-Path -LiteralPath 'native/init/linker.ld').Path
    & cargo "+$toolchain" rustc --manifest-path native/init/Cargo.toml --target x86_64-unknown-none `
        --target-dir target/native-init --release --locked --bin zi-native-init -- `
        '-C' 'link-arg=--no-pie' '-C' "link-arg=-T$initLink"
    if ($LASTEXITCODE) { throw 'Native init build failed' }
    $env:ZI_NATIVE_INIT = (Resolve-Path -LiteralPath 'target/native-init/x86_64-unknown-none/release/zi-native-init').Path
    if ($Example -or $ExampleFault -or $StorageExample -or $InferenceExample) {
        $exampleArgs = if ($ExampleFault) { @('--features', 'fault-test') }
            elseif ($StorageExample) { @('--features', 'storage-test') } else { @() }
        if ($InferenceExample) { $exampleArgs = @('--features', 'inference-test') }
        # Cargo can reuse a cached feature build without replacing the top-level
        # executable on Windows. Keep the fault example in a separate target.
        $exampleTarget = if ($ExampleFault) { 'target/native-example-fault' }
            elseif ($StorageExample) { 'target/native-example-storage' }
            elseif ($InferenceExample) { 'target/native-example-inference' } else { 'target/native-example' }
        & cargo "+$toolchain" rustc --manifest-path native/example/Cargo.toml --target x86_64-unknown-none `
            --target-dir $exampleTarget --release --locked --bin zi-native-example @exampleArgs -- `
            '-C' 'link-arg=--no-pie' '-C' "link-arg=-T$initLink"
        if ($LASTEXITCODE) { throw 'Native example build failed' }
        $env:ZI_NATIVE_APP = (Resolve-Path -LiteralPath "$exampleTarget/x86_64-unknown-none/release/zi-native-example").Path
    } elseif ($AppElf) {
        $env:ZI_NATIVE_APP = (Resolve-Path -LiteralPath $AppElf).Path
    } else {
        Remove-Item Env:ZI_NATIVE_APP -ErrorAction SilentlyContinue
    }
    $featureArgs = if ($CrashTest) { @('--features', 'crash-test') } else { @() }
    $kernelTarget = if ($CrashTest) { 'target/native-kernel-crash' } else { 'target/native-kernel' }
    & cargo "+$toolchain" rustc --manifest-path native/kernel/Cargo.toml --target x86_64-unknown-none `
        --target-dir $kernelTarget --release --locked --bin zi-native-kernel @featureArgs -- `
        '-C' 'link-arg=-pie' '-C' 'link-arg=--no-dynamic-linker' '-C' "link-arg=-T$link"
    if ($LASTEXITCODE) { throw 'Native kernel build failed' }
    $env:ZI_NATIVE_KERNEL = (Resolve-Path -LiteralPath "$kernelTarget/x86_64-unknown-none/release/zi-native-kernel").Path
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    & cargo "+$toolchain" rustc --manifest-path native/loader/Cargo.toml --target x86_64-unknown-uefi `
        --target-dir target/native-loader --release --locked -- '-C' 'link-arg=/timestamp:0' '-C' 'link-arg=/debug:none'
    if ($LASTEXITCODE) { throw 'Native UEFI loader build failed' }
    $boot = 'build/native-esp/EFI/BOOT'
    New-Item -ItemType Directory -Force -Path $boot | Out-Null
    Copy-Item -LiteralPath 'target/native-loader/x86_64-unknown-uefi/release/zi-native-loader.efi' `
        -Destination "$boot/BOOTX64.EFI" -Force
    & python scripts/pack-iso.py --loader "$boot/BOOTX64.EFI" --output build/ziy-native.iso
    if ($LASTEXITCODE) { throw 'Native UEFI ISO creation failed' }
    Write-Output 'Native UEFI boot media: build/ziy-native.iso'
} finally {
    if ($null -eq $oldFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue } else { $env:RUSTFLAGS = $oldFlags }
    if ($null -eq $oldKernel) { Remove-Item Env:ZI_NATIVE_KERNEL -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_KERNEL = $oldKernel }
    if ($null -eq $oldInit) { Remove-Item Env:ZI_NATIVE_INIT -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_INIT = $oldInit }
    if ($null -eq $oldApp) { Remove-Item Env:ZI_NATIVE_APP -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_APP = $oldApp }
    Pop-Location
}
