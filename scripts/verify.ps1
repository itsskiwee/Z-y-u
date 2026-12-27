param([switch]$NativeOnly)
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
    if (-not $NativeOnly) { Invoke-ZiyouVerificationStep 'Desktop and UEFI builds' { .\scripts\build-uefi.ps1 } }
    Invoke-ZiyouVerificationStep 'Native build' { .\scripts\build-native.ps1 }
    # The Windows GNU host linker can fail on non-ASCII output paths.
    $hostTarget = Join-Path ([System.IO.Path]::GetTempPath()) 'ziyou-cargo-host'
    Invoke-ZiyouVerificationStep 'Native kernel unit tests' {
        cargo test --manifest-path native/kernel/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native tensor unit tests' {
        cargo test --manifest-path native/tensor/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native GGUF host example check' {
        cargo check --manifest-path native/tensor/Cargo.toml --example validate-gguf --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native security unit tests' {
        cargo test --manifest-path native/security/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Encrypted account vault tests' {
        cargo test --manifest-path native/security/Cargo.toml --lib --release --features sealed-accounts --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Account provisioning tests' {
        python -m unittest discover -s tests -p test_accounts.py
    }
    Invoke-ZiyouVerificationStep 'Native authenticated encryption unit tests' {
        cargo test --manifest-path native/file-crypto/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native offline update tests' {
        python -m unittest discover -s tests -p test_native_update.py
    }
    Invoke-ZiyouVerificationStep 'Native release inventory tests' {
        python -m unittest discover -s tests -p test_native_sbom.py
    }
    Invoke-ZiyouVerificationStep 'Release packaging and signing key tests' {
        python -m unittest discover -s tests -p test_release_tools.py
    }
    Invoke-ZiyouVerificationStep 'Native socket API check' {
        cargo check --manifest-path native/network/Cargo.toml --locked --target-dir $hostTarget
    }
    Invoke-ZiyouVerificationStep 'Native Llama fixture reproducibility' {
        python scripts/make-native-llama-fixture.py --check
    }
    Invoke-ZiyouVerificationStep 'ATLAS benchmark adapter tests' {
        python -m unittest discover -s tests -p test_atlas_native_bench.py
    }
    Invoke-ZiyouVerificationStep 'Native desktop memory and drawing tests' {
        cargo test --manifest-path native/desktop/Cargo.toml --lib --locked --target-dir $hostTarget
    }
    if (-not $NativeOnly) {
        Invoke-ZiyouVerificationStep 'Desktop unit tests' { cargo test -p zi-apps -p zi-desktop -p zi-browser -p zi-ui --lib --locked }
        Invoke-ZiyouVerificationStep 'Host memory benchmarks' {
            cargo run -p zi-benchmarks --release --locked | Set-Content -Encoding utf8 build/memory-benchmarks.csv
        }
    }
    Invoke-ZiyouVerificationStep 'Native UEFI boot' { python tests/native.py }
    Invoke-ZiyouVerificationStep 'Native boot tampering rejection' { python tests/native_boot_security.py }
    Invoke-ZiyouVerificationStep 'Native boot rollback and Secure Boot policy' { python tests/native_trust.py }
    Invoke-ZiyouVerificationStep 'Native AVX context switching' { python tests/native.py --cpu max --require-avx }
    Invoke-ZiyouVerificationStep 'NX requirement' { python tests/native.py --no-nx }
    try {
        Invoke-ZiyouVerificationStep 'Native example build' { .\scripts\build-native.ps1 -Example }
        Invoke-ZiyouVerificationStep 'Native example execution' { python tests/native.py --app }
        Invoke-ZiyouVerificationStep 'Native user fault build' { .\scripts\build-native.ps1 -ExampleFault }
        Invoke-ZiyouVerificationStep 'Native user fault isolation' { python tests/native.py --user-fault }
        Invoke-ZiyouVerificationStep 'Native region protection build' { .\scripts\build-native.ps1 -RegionFaultTest }
        Invoke-ZiyouVerificationStep 'Native region protection' { python tests/native.py --region-fault }
        Invoke-ZiyouVerificationStep 'Native memory exhaustion build' { .\scripts\build-native.ps1 -MemoryExhaustionTest }
        Invoke-ZiyouVerificationStep 'Native memory exhaustion' { python tests/native.py --memory-exhaustion }
        Invoke-ZiyouVerificationStep 'Native syscall fuzz build' { .\scripts\build-native.ps1 -SyscallFuzz }
        Invoke-ZiyouVerificationStep 'Native malformed syscalls' { python tests/native.py --syscall-fuzz }
        Invoke-ZiyouVerificationStep 'Native syscall allowlist build' { .\scripts\build-native.ps1 -SyscallPolicyTest }
        Invoke-ZiyouVerificationStep 'Native syscall allowlist enforcement' { python tests/native.py --syscall-policy }
        Invoke-ZiyouVerificationStep 'Native stack canary build' { .\scripts\build-native.ps1 -CanaryTest }
        Invoke-ZiyouVerificationStep 'Native stack canary detection' { python tests/native.py --canary --cpu max }
        Invoke-ZiyouVerificationStep 'Native desktop build' { .\scripts\build-native.ps1 -Desktop }
        Invoke-ZiyouVerificationStep 'Native desktop and FAT32 workflows' { python tests/native_desktop.py }
        Invoke-ZiyouVerificationStep 'Native ACPI shutdown and persistence' { python tests/native_shutdown.py }
        Invoke-ZiyouVerificationStep 'Native endurance workload smoke test' { python tests/native_endurance.py --seconds 15 --interval 3 }
        Invoke-ZiyouVerificationStep 'Native low-memory desktop build' { .\scripts\build-native.ps1 -Desktop -LowMemory }
        Invoke-ZiyouVerificationStep 'Native low-memory desktop workflows at 64 MiB' { python tests/native_desktop.py --memory 64M }
        Invoke-ZiyouVerificationStep 'Native UHCI desktop build' { .\scripts\build-native.ps1 -Desktop -UsbUhci }
        Invoke-ZiyouVerificationStep 'Native UHCI keyboard and mouse' { python tests/native_usb.py }
        Invoke-ZiyouVerificationStep 'Native USB FAT32 persistence' { python tests/native_desktop.py --usb-storage }
        Invoke-ZiyouVerificationStep 'Native USB shutdown and persistence' { python tests/native_shutdown.py --controller USB }
        Invoke-ZiyouVerificationStep 'Native hardware entropy reseeding' { python tests/native_endurance.py --seconds 70 --interval 15 --cpu max --require-reseed }
        Invoke-ZiyouVerificationStep 'Native authentication and filesystem isolation' { python tests/native_auth.py }
        Invoke-ZiyouVerificationStep 'Native encrypted account vault and login' { python tests/native_auth.py --sealed }
        Invoke-ZiyouVerificationStep 'Native recovery console' { python tests/native_recovery.py }
        Invoke-ZiyouVerificationStep 'Native storage build' { .\scripts\build-native.ps1 -StorageExample }
        Invoke-ZiyouVerificationStep 'Native FAT32 and file mappings' { python tests/native_storage.py }
        Invoke-ZiyouVerificationStep 'Native network build' { .\scripts\build-native.ps1 -NetworkExample }
        Invoke-ZiyouVerificationStep 'Native Ethernet TCP and UDP' { python tests/native_network.py }
        Invoke-ZiyouVerificationStep 'Native deny-all firewall build' { .\scripts\build-native.ps1 -NetworkExample -NetworkPolicy tests/fixtures/deny-network.policy }
        Invoke-ZiyouVerificationStep 'Native firewall denial' { python tests/native_network.py --expect-denied }
        Invoke-ZiyouVerificationStep 'Native encrypted file build' { .\scripts\build-native.ps1 -CryptoExample }
        Invoke-ZiyouVerificationStep 'Native encrypted file round trip' { python tests/native_storage.py --crypto --controller ATA }
        Invoke-ZiyouVerificationStep 'Native inference build' { .\scripts\build-native.ps1 -InferenceExample }
        Invoke-ZiyouVerificationStep 'Native GGUF inference and mapping' { python tests/native_storage.py --inference }
        Invoke-ZiyouVerificationStep 'Native AVX2 tensor execution' { python tests/native_storage.py --inference --controller NVMe --cpu max --require-avx }
        Invoke-ZiyouVerificationStep 'Native transformer build' { .\scripts\build-native.ps1 -TransformerExample }
        Invoke-ZiyouVerificationStep 'Native GGUF tokenizer and decoder' { python tests/native_storage.py --transformer }
        Invoke-ZiyouVerificationStep 'Native crash dump build' { .\scripts\build-native.ps1 -CrashTest }
        Invoke-ZiyouVerificationStep 'Native crash dump' { python tests/native.py --crash }
    } finally {
        Invoke-ZiyouVerificationStep 'Restore default native image' { .\scripts\build-native.ps1 }
    }
    if ($NativeOnly) {
        Write-Host 'All native verification steps passed.'
        return
    }
    Invoke-ZiyouVerificationStep 'Reproducible UEFI loaders' { python tests/reproducible.py }
    Invoke-ZiyouVerificationStep 'BIOS boot and desktop' { python tests/boot.py }
    Invoke-ZiyouVerificationStep 'Desktop interactions' { python tests/desktop.py }
    Invoke-ZiyouVerificationStep 'Desktop lock' { python tests/desktop_lock.py }
    Invoke-ZiyouVerificationStep 'File and terminal workflows' { python tests/workflows.py }
    Invoke-ZiyouVerificationStep 'File permissions' { python tests/permissions.py }
    Invoke-ZiyouVerificationStep 'Calendar, editor and settings' { python tests/desktop_features.py }
    Invoke-ZiyouVerificationStep 'Low-storage warning' { python tests/capacity_warning.py }
    Invoke-ZiyouVerificationStep 'Interrupted writes' { python tests/power_loss.py }
    Invoke-ZiyouVerificationStep 'UEFI disk boot' { python tests/uefi.py }
    Invoke-ZiyouVerificationStep 'UEFI ISO boot with data volume' { python tests/uefi.py --iso }
    Invoke-ZiyouVerificationStep 'UEFI ISO boot' { python tests/uefi.py --iso --no-data }
    Invoke-ZiyouVerificationStep 'Hybrid BIOS boot' { python tests/uefi.py --bios }
    Write-Host 'All verification steps passed.'
} finally {
    Pop-Location
}
