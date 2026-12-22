$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Invoke-ZiyouVerificationStep {
    param([string]$Name, [scriptblock]$Action)
    Write-Host "=== $Name ==="
    & $Action
    if ($LASTEXITCODE -ne 0) { throw "$Name failed with exit code $LASTEXITCODE" }
}

Push-Location -LiteralPath $root
try {
    Invoke-ZiyouVerificationStep 'Desktop and UEFI builds' { .\scripts\build-uefi.ps1 }
    Invoke-ZiyouVerificationStep 'Native build' { .\scripts\build-native.ps1 }
    # The Windows GNU host linker can fail on non-ASCII output paths.
    $hostTarget = Join-Path ([System.IO.Path]::GetTempPath()) 'ziyou-cargo-host'
    Invoke-ZiyouVerificationStep 'Native kernel unit tests' {
        cargo test --manifest-path native/kernel/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native tensor unit tests' {
        cargo test --manifest-path native/tensor/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Desktop unit tests' { cargo test -p zi-apps -p zi-desktop -p zi-browser -p zi-ui --lib --locked }
    Invoke-ZiyouVerificationStep 'Host memory benchmarks' {
        cargo run -p zi-benchmarks --release --locked | Set-Content -Encoding utf8 build/memory-benchmarks.csv
    }
    Invoke-ZiyouVerificationStep 'Native UEFI boot' { python tests/native.py }
    Invoke-ZiyouVerificationStep 'Native AVX context switching' { python tests/native.py --cpu max --require-avx }
    Invoke-ZiyouVerificationStep 'NX requirement' { python tests/native.py --no-nx }
    try {
        Invoke-ZiyouVerificationStep 'Native example build' { .\scripts\build-native.ps1 -Example }
        Invoke-ZiyouVerificationStep 'Native example execution' { python tests/native.py --app }
        Invoke-ZiyouVerificationStep 'Native user fault build' { .\scripts\build-native.ps1 -ExampleFault }
        Invoke-ZiyouVerificationStep 'Native user fault isolation' { python tests/native.py --user-fault }
        Invoke-ZiyouVerificationStep 'Native storage build' { .\scripts\build-native.ps1 -StorageExample }
        Invoke-ZiyouVerificationStep 'Native FAT32 and file mappings' { python tests/native_storage.py }
        Invoke-ZiyouVerificationStep 'Native inference build' { .\scripts\build-native.ps1 -InferenceExample }
        Invoke-ZiyouVerificationStep 'Native GGUF inference and mapping' { python tests/native_storage.py --inference }
        Invoke-ZiyouVerificationStep 'Native AVX2 tensor execution' { python tests/native_storage.py --inference --controller NVMe --cpu max --require-avx }
        Invoke-ZiyouVerificationStep 'Native crash dump build' { .\scripts\build-native.ps1 -CrashTest }
        Invoke-ZiyouVerificationStep 'Native crash dump' { python tests/native.py --crash }
    } finally {
        Invoke-ZiyouVerificationStep 'Restore default native image' { .\scripts\build-native.ps1 }
    }
    Invoke-ZiyouVerificationStep 'Reproducible UEFI loaders' { python tests/reproducible.py }
    Invoke-ZiyouVerificationStep 'BIOS boot and desktop' { python tests/boot.py }
    Invoke-ZiyouVerificationStep 'Desktop interactions' { python tests/desktop.py }
    Invoke-ZiyouVerificationStep 'File and terminal workflows' { python tests/workflows.py }
    Invoke-ZiyouVerificationStep 'File permissions' { python tests/permissions.py }
    Invoke-ZiyouVerificationStep 'Calendar, editor and settings' { python tests/desktop_features.py }
    Invoke-ZiyouVerificationStep 'Low-storage warning' { python tests/capacity_warning.py }
    Invoke-ZiyouVerificationStep 'Interrupted writes' { python tests/power_loss.py }
    Invoke-ZiyouVerificationStep 'UEFI disk boot' { python tests/uefi.py }
    Invoke-ZiyouVerificationStep 'UEFI ISO boot' { python tests/uefi.py --iso --no-data }
    Invoke-ZiyouVerificationStep 'Hybrid BIOS boot' { python tests/uefi.py --bios }
    Write-Host 'All verification steps passed.'
} finally {
    Pop-Location
}
