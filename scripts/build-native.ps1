param(
    [string]$AppElf,
    [switch]$Desktop,
    [switch]$LowMemory,
    [switch]$UsbUhci,
    [switch]$Recovery,
    [switch]$Example,
    [switch]$ExampleFault,
    [switch]$RegionFaultTest,
    [switch]$MemoryExhaustionTest,
    [switch]$StorageExample,
    [switch]$CryptoExample,
    [switch]$SyscallFuzz,
    [switch]$SyscallPolicyTest,
    [switch]$StackProtection,
    [switch]$CanaryTest,
    [switch]$InferenceExample,
    [switch]$TransformerExample,
    [switch]$RealModelExample,
    [switch]$NetworkExample,
    [switch]$CrashTest,
    [string]$SigningKey,
    [string]$AccountsFile,
    [string]$SealedAccountsFile,
    [string]$NetworkPolicy,
    [string]$SyscallPolicy,
    [string]$SecureBootCertificate,
    [string]$SecureBootKey,
    [UInt64]$ReleaseVersion = 1,
    [UInt64]$MinimumVersion = 1,
    [switch]$Production,
    [switch]$PublicPreview
)
$ErrorActionPreference = 'Stop'
$selectionCount = [int][bool]$AppElf + [int]$Desktop.IsPresent + [int]$Recovery.IsPresent + [int]$Example.IsPresent + [int]$ExampleFault.IsPresent + [int]$RegionFaultTest.IsPresent + [int]$MemoryExhaustionTest.IsPresent + [int]$StorageExample.IsPresent + [int]$CryptoExample.IsPresent + [int]$SyscallFuzz.IsPresent + [int]$SyscallPolicyTest.IsPresent + [int]$InferenceExample.IsPresent + [int]$TransformerExample.IsPresent + [int]$RealModelExample.IsPresent + [int]$NetworkExample.IsPresent
if ($selectionCount -gt 1) {
    throw 'Choose one application or example'
}
if ($CanaryTest -and $CrashTest) { throw 'Choose either the canary test or crash test' }
$root = Split-Path -Parent $PSScriptRoot
$toolchain = '1.99.0-x86_64-pc-windows-gnu'
$oldFlags = $env:RUSTFLAGS
$oldKernel = $env:ZI_NATIVE_KERNEL
$oldInit = $env:ZI_NATIVE_INIT
$oldApp = $env:ZI_NATIVE_APP
$oldBootKey = $env:ZI_BOOT_PUBLIC_KEY
$oldManifest = $env:ZI_BOOT_MANIFEST
$oldMinimum = $env:ZI_BOOT_MIN_VERSION
$oldSecure = $env:ZI_BOOT_REQUIRE_SECURE
$oldAccounts = $env:ZI_NATIVE_ACCOUNTS
$oldNetworkPolicy = $env:ZI_NETWORK_POLICY
$oldSyscallPolicy = $env:ZI_SYSCALL_POLICY
Push-Location -LiteralPath $root
try {
    if ($PublicPreview -and (-not $Desktop -or -not $SigningKey -or $Production -or
        $AccountsFile -or $SealedAccountsFile -or $NetworkPolicy -or $SyscallPolicy -or $LowMemory -or $UsbUhci -or
        $CrashTest -or $CanaryTest -or $StackProtection)) {
        throw 'Public preview requires only -Desktop and an explicit -SigningKey'
    }
    if ($ReleaseVersion -lt 1 -or $MinimumVersion -lt 1 -or $MinimumVersion -gt $ReleaseVersion) {
        throw 'Release and minimum versions must be positive, and minimum cannot exceed release'
    }
    if ($Production -and -not $SigningKey) { throw 'Production builds require an explicit signing key' }
    if ($Production -and $CrashTest) { throw 'Production builds cannot include the crash-test feature' }
    if ($Production -and $CanaryTest) { throw 'Production builds cannot include the canary-test feature' }
    if ($AccountsFile -and $SealedAccountsFile) { throw 'Choose one account database format' }
    if ($Production -and ((-not $Desktop -and -not $Recovery) -or -not $SealedAccountsFile -or -not $SecureBootCertificate -or -not $SecureBootKey)) {
        throw 'Production builds require -Desktop or -Recovery, -SealedAccountsFile, -SecureBootCertificate and -SecureBootKey'
    }
    if ($Production) {
        $null = Get-Command sbsign, sbverify -ErrorAction Stop
        $SecureBootCertificate = (Resolve-Path -LiteralPath $SecureBootCertificate).Path
        $SecureBootKey = (Resolve-Path -LiteralPath $SecureBootKey).Path
    }
    if ($Recovery -and -not $AccountsFile -and -not $SealedAccountsFile) { throw 'Recovery builds require an account database' }
    if ($LowMemory -and -not $Desktop -and -not $Recovery) { throw '-LowMemory requires -Desktop or -Recovery' }
    if ($AccountsFile -or $SealedAccountsFile) {
        if (-not $Desktop -and -not $Recovery) { throw 'Account authentication requires -Desktop or -Recovery' }
        $accountPath = if ($SealedAccountsFile) { $SealedAccountsFile } else { $AccountsFile }
        $accountCheck = if ($SealedAccountsFile) { 'check-sealed' } else { 'list' }
        $env:ZI_NATIVE_ACCOUNTS = (Resolve-Path -LiteralPath $accountPath).Path
        & python scripts/accounts.py $env:ZI_NATIVE_ACCOUNTS $accountCheck
        if ($LASTEXITCODE) { throw 'Account database validation failed' }
    } else { Remove-Item Env:ZI_NATIVE_ACCOUNTS -ErrorAction SilentlyContinue }
    if ($NetworkExample -and -not $NetworkPolicy) { $NetworkPolicy = 'native/network/example.policy' }
    if ($NetworkPolicy) { $env:ZI_NETWORK_POLICY = (Resolve-Path -LiteralPath $NetworkPolicy).Path }
    else { Remove-Item Env:ZI_NETWORK_POLICY -ErrorAction SilentlyContinue }
    if ($SyscallPolicyTest -and -not $SyscallPolicy) { $SyscallPolicy = 'tests/fixtures/restricted-syscalls.policy' }
    if ($SyscallPolicy -and ($selectionCount -eq 0 -or $Recovery)) { throw 'A syscall policy requires an application' }
    if ($SyscallPolicy) { $env:ZI_SYSCALL_POLICY = (Resolve-Path -LiteralPath $SyscallPolicy).Path }
    else { Remove-Item Env:ZI_SYSCALL_POLICY -ErrorAction SilentlyContinue }
    if (-not $SigningKey) {
        $SigningKey = Join-Path $root 'local/boot-signing/development-ed25519.pem'
        if (-not (Test-Path -LiteralPath $SigningKey)) {
            & python scripts/sign-artifact.py keygen $SigningKey
            if ($LASTEXITCODE) { throw 'Development signing key creation failed' }
        }
        Write-Warning 'Using a local development boot key. Production requires a separately protected signing key and firmware Secure Boot.'
    }
    $SigningKey = (Resolve-Path -LiteralPath $SigningKey).Path
    if (-not $Production) {
        # Keys made by older scripts inherited the folder's permissions.
        & python scripts/sign-artifact.py protect $SigningKey
        if ($LASTEXITCODE) { throw 'Signing key protection failed' }
    }
    $link = (Resolve-Path -LiteralPath 'native/kernel/linker.ld').Path
    # Keep Dalek's vector backends, and their register state, out of the kernel.
    $env:RUSTFLAGS = '-C relocation-model=pic -C no-redzone=yes --cfg curve25519_dalek_backend="serial"'
    $initLink = (Resolve-Path -LiteralPath 'native/init/linker.ld').Path
    $appLink = (Resolve-Path -LiteralPath 'native/init/pie.ld').Path
    & cargo "+$toolchain" rustc --manifest-path native/init/Cargo.toml --target x86_64-unknown-none `
        --target-dir target/native-init --release --locked --bin zi-native-init -- `
        '-C' 'link-arg=--no-pie' '-C' "link-arg=-T$initLink"
    if ($LASTEXITCODE) { throw 'Native init build failed' }
    $env:ZI_NATIVE_INIT = (Resolve-Path -LiteralPath 'target/native-init/x86_64-unknown-none/release/zi-native-init').Path
    if ($Desktop -or $Recovery) {
        $desktopTarget = if ($Recovery) { 'target/native-desktop-recovery' } else { 'target/native-desktop' }
        if ($LowMemory) { $desktopTarget += '-low-memory' }
        $features = @()
        if ($Recovery) { $features += 'recovery' }
        if ($LowMemory) { $features += 'low-memory' }
        $desktopFeatures = if ($features.Count) { @('--features', ($features -join ',')) } else { @() }
        & cargo "+$toolchain" rustc --manifest-path native/desktop/Cargo.toml --target x86_64-unknown-none `
            --target-dir $desktopTarget --release --locked --bin zi-native-desktop @desktopFeatures -- `
            '-C' 'link-arg=-pie' '-C' 'link-arg=--no-dynamic-linker' '-C' "link-arg=-T$appLink"
        if ($LASTEXITCODE) { throw 'Native desktop build failed' }
        $env:ZI_NATIVE_APP = (Resolve-Path -LiteralPath "$desktopTarget/x86_64-unknown-none/release/zi-native-desktop").Path
    } elseif ($Example -or $ExampleFault -or $RegionFaultTest -or $MemoryExhaustionTest -or $StorageExample -or $CryptoExample -or $SyscallFuzz -or $SyscallPolicyTest -or $InferenceExample -or $TransformerExample -or $RealModelExample -or $NetworkExample) {
        $exampleArgs = if ($ExampleFault) { @('--features', 'fault-test') }
            elseif ($RegionFaultTest) { @('--features', 'region-fault-test') }
            elseif ($MemoryExhaustionTest) { @('--features', 'oom-test') }
            elseif ($StorageExample) { @('--features', 'storage-test') } else { @() }
        if ($InferenceExample) { $exampleArgs = @('--features', 'inference-test') }
        if ($CryptoExample) { $exampleArgs = @('--features', 'crypto-test') }
        if ($SyscallFuzz) { $exampleArgs = @('--features', 'syscall-fuzz') }
        if ($SyscallPolicyTest) { $exampleArgs = @('--features', 'syscall-policy-test') }
        if ($TransformerExample) { $exampleArgs = @('--features', 'transformer-test') }
        if ($RealModelExample) { $exampleArgs = @('--features', 'real-model-test') }
        if ($NetworkExample) { $exampleArgs = @('--features', 'network-test') }
        # Cargo can reuse a cached feature build without replacing the top-level
        # executable on Windows. Keep the fault example in a separate target.
        $exampleTarget = if ($ExampleFault) { 'target/native-example-fault' }
            elseif ($RegionFaultTest) { 'target/native-example-region-fault' }
            elseif ($MemoryExhaustionTest) { 'target/native-example-oom' }
            elseif ($StorageExample) { 'target/native-example-storage' }
            elseif ($CryptoExample) { 'target/native-example-crypto' }
            elseif ($SyscallFuzz) { 'target/native-example-syscall-fuzz' }
            elseif ($SyscallPolicyTest) { 'target/native-example-syscall-policy' }
            elseif ($InferenceExample) { 'target/native-example-inference' }
            elseif ($RealModelExample) { 'target/native-example-real-model' }
            elseif ($TransformerExample) { 'target/native-example-transformer' }
            elseif ($NetworkExample) { 'target/native-example-network' } else { 'target/native-example' }
        & cargo "+$toolchain" rustc --manifest-path native/example/Cargo.toml --target x86_64-unknown-none `
            --target-dir $exampleTarget --release --locked --bin zi-native-example @exampleArgs -- `
            '-C' 'link-arg=-pie' '-C' 'link-arg=--no-dynamic-linker' '-C' "link-arg=-T$appLink"
        if ($LASTEXITCODE) { throw 'Native example build failed' }
        $env:ZI_NATIVE_APP = (Resolve-Path -LiteralPath "$exampleTarget/x86_64-unknown-none/release/zi-native-example").Path
    } elseif ($AppElf) {
        $env:ZI_NATIVE_APP = (Resolve-Path -LiteralPath $AppElf).Path
    } else {
        Remove-Item Env:ZI_NATIVE_APP -ErrorAction SilentlyContinue
    }
    $features = @()
    if ($CrashTest) { $features += 'crash-test' }
    if ($Desktop) { $features += 'desktop' }
    if ($Recovery) { $features += 'recovery' }
    if ($AccountsFile) { $features += 'authenticated' }
    if ($SealedAccountsFile) { $features += 'sealed-accounts' }
    if ($StorageExample -or $CryptoExample -or $SyscallFuzz -or $InferenceExample -or $TransformerExample -or $RealModelExample -or $NetworkExample) { $features += 'storage-app' }
    if ($NetworkExample -or $NetworkPolicy) { $features += 'network' }
    if ($UsbUhci) { $features += 'usb-uhci' }
    $useCanaries = $Production -or $StackProtection -or $CanaryTest
    $kernelToolchain = $toolchain
    $kernelCargoFlags = @()
    if ($useCanaries) {
        $kernelToolchain = 'nightly-2026-11-17-x86_64-pc-windows-gnu'
        $features += 'stack-protector'
        if ($CanaryTest) { $features += 'canary-test' }
        $env:RUSTFLAGS += ' -Z stack-protector=strong'
        # Rebuild core and compiler builtins with the same mitigation.
        $kernelCargoFlags = @('-Z', 'build-std=core,compiler_builtins', '-Z', 'build-std-features=compiler-builtins-mem')
    }
    $featureArgs = if ($features.Count) { @('--features', ($features -join ',')) } else { @() }
    $kernelTarget = if ($CrashTest) { 'target/native-kernel-crash' }
        elseif ($Recovery) { 'target/native-kernel-recovery' }
        elseif ($AccountsFile) { 'target/native-kernel-authenticated' }
        elseif ($SealedAccountsFile) { 'target/native-kernel-sealed' }
        elseif ($Desktop) { 'target/native-kernel-desktop' }
        elseif ($NetworkExample) { 'target/native-kernel-network' }
        elseif ($StorageExample -or $CryptoExample -or $SyscallFuzz -or $InferenceExample -or $TransformerExample -or $RealModelExample) { 'target/native-kernel-storage' }
        else { 'target/native-kernel' }
    if ($UsbUhci) { $kernelTarget += '-usb-uhci' }
    if ($useCanaries) {
        # The Windows GNU host linker cannot reliably open proc-macro objects
        # under a non-ASCII workspace path when rebuilding core for canaries.
        $canaryName = (Split-Path -Leaf $kernelTarget) + '-canary'
        $kernelTarget = Join-Path ([System.IO.Path]::GetTempPath()) $canaryName
    }
    & cargo "+$kernelToolchain" @kernelCargoFlags rustc --manifest-path native/kernel/Cargo.toml --target x86_64-unknown-none `
        --target-dir $kernelTarget --release --locked --bin zi-native-kernel @featureArgs -- `
        '-C' 'link-arg=-pie' '-C' 'link-arg=--no-dynamic-linker' '-C' "link-arg=-T$link"
    if ($LASTEXITCODE) { throw 'Native kernel build failed' }
    $env:ZI_NATIVE_KERNEL = (Resolve-Path -LiteralPath "$kernelTarget/x86_64-unknown-none/release/zi-native-kernel").Path
    New-Item -ItemType Directory -Force -Path build/native-trust | Out-Null
    $env:ZI_BOOT_PUBLIC_KEY = Join-Path $root 'build/native-trust/public.bin'
    $env:ZI_BOOT_MANIFEST = Join-Path $root 'build/native-trust/kernel.manifest'
    $env:ZI_BOOT_MIN_VERSION = "$MinimumVersion"
    $env:ZI_BOOT_REQUIRE_SECURE = if ($Production) { '1' } else { '0' }
    & python scripts/sign-artifact.py sign $env:ZI_NATIVE_KERNEL --key $SigningKey `
        --public-key $env:ZI_BOOT_PUBLIC_KEY --manifest $env:ZI_BOOT_MANIFEST --kind kernel --version $ReleaseVersion
    if ($LASTEXITCODE) { throw 'Native kernel signing failed' }
    $env:RUSTFLAGS = '--cfg curve25519_dalek_backend="serial"'
    & cargo "+$toolchain" rustc --manifest-path native/loader/Cargo.toml --target x86_64-unknown-uefi `
        --target-dir target/native-loader --release --locked -- '-C' 'link-arg=/timestamp:0' '-C' 'link-arg=/debug:none'
    if ($LASTEXITCODE) { throw 'Native UEFI loader build failed' }
    $boot = 'build/native-esp/EFI/BOOT'
    New-Item -ItemType Directory -Force -Path $boot | Out-Null
    $loader = 'target/native-loader/x86_64-unknown-uefi/release/zi-native-loader.efi'
    if ($Production) {
        & sbsign --key $SecureBootKey --cert $SecureBootCertificate --output "$boot/BOOTX64.EFI" $loader
        if ($LASTEXITCODE) { throw 'UEFI signing failed' }
        & sbverify --cert $SecureBootCertificate "$boot/BOOTX64.EFI"
        if ($LASTEXITCODE) { throw 'UEFI signature verification failed' }
    } else { Copy-Item -LiteralPath $loader -Destination "$boot/BOOTX64.EFI" -Force }
    & python scripts/pack-iso.py --loader "$boot/BOOTX64.EFI" --output build/ziy-native.iso
    if ($LASTEXITCODE) { throw 'Native UEFI ISO creation failed' }
    # Packaging accepts only an image whose recorded options are safe to publish.
    [ordered]@{
        sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath build/ziy-native.iso).Hash.ToLowerInvariant()
        kernel_features = @($features)
        application = if ($PublicPreview) { 'desktop' } else { 'development' }
        profile = if ($PublicPreview) { 'public-preview' } else { 'development' }
    } | ConvertTo-Json | Set-Content -Encoding ascii build/ziy-native.build.json
    Write-Output 'Native UEFI boot media: build/ziy-native.iso'
} finally {
    if ($null -eq $oldFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue } else { $env:RUSTFLAGS = $oldFlags }
    if ($null -eq $oldKernel) { Remove-Item Env:ZI_NATIVE_KERNEL -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_KERNEL = $oldKernel }
    if ($null -eq $oldInit) { Remove-Item Env:ZI_NATIVE_INIT -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_INIT = $oldInit }
    if ($null -eq $oldApp) { Remove-Item Env:ZI_NATIVE_APP -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_APP = $oldApp }
    if ($null -eq $oldBootKey) { Remove-Item Env:ZI_BOOT_PUBLIC_KEY -ErrorAction SilentlyContinue } else { $env:ZI_BOOT_PUBLIC_KEY = $oldBootKey }
    if ($null -eq $oldManifest) { Remove-Item Env:ZI_BOOT_MANIFEST -ErrorAction SilentlyContinue } else { $env:ZI_BOOT_MANIFEST = $oldManifest }
    if ($null -eq $oldMinimum) { Remove-Item Env:ZI_BOOT_MIN_VERSION -ErrorAction SilentlyContinue } else { $env:ZI_BOOT_MIN_VERSION = $oldMinimum }
    if ($null -eq $oldSecure) { Remove-Item Env:ZI_BOOT_REQUIRE_SECURE -ErrorAction SilentlyContinue } else { $env:ZI_BOOT_REQUIRE_SECURE = $oldSecure }
    if ($null -eq $oldAccounts) { Remove-Item Env:ZI_NATIVE_ACCOUNTS -ErrorAction SilentlyContinue } else { $env:ZI_NATIVE_ACCOUNTS = $oldAccounts }
    if ($null -eq $oldNetworkPolicy) { Remove-Item Env:ZI_NETWORK_POLICY -ErrorAction SilentlyContinue } else { $env:ZI_NETWORK_POLICY = $oldNetworkPolicy }
    if ($null -eq $oldSyscallPolicy) { Remove-Item Env:ZI_SYSCALL_POLICY -ErrorAction SilentlyContinue } else { $env:ZI_SYSCALL_POLICY = $oldSyscallPolicy }
    Pop-Location
}
