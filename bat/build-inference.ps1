param(
    [Parameter(Mandatory)]
    [string] $Work
)

$ErrorActionPreference = 'Stop'

function Invoke-Checked([string] $Program, [string[]] $Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

function Get-ArchiveHash([string] $File) {
    $stream = [IO.File]::OpenRead($file)
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '')
    } finally {
        $sha256.Dispose()
        $stream.Dispose()
    }
}

function Get-VerifiedArchive([string] $Name, [string] $Url, [string] $Expected) {
    $file = Join-Path $Work $Name
    if ((Test-Path -LiteralPath $file -PathType Leaf) -and (Get-ArchiveHash $file) -eq $Expected) {
        return $file
    }
    $partial = "$file.part"
    try {
        Invoke-Checked curl.exe @('-fsSL', '--retry', '3', '-o', $partial, $Url)
        $actual = Get-ArchiveHash $partial
        if ($actual -ne $Expected) {
            throw "SHA-256 mismatch for ${file}: expected $Expected, got $actual"
        }
        Move-Item -LiteralPath $partial -Destination $file -Force
    } finally {
        if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
    }
    return $file
}

function Expand-VulkanSdk([string] $Installer, [string] $Sdk) {
    # Extract the embedded Bin, Include and Lib archives from the SHA-256-pinned
    # Qt installer as data. The byte ranges are specific to SDK 1.4.370.0 x64.
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Installer))
    $payload = Join-Path $Sdk 'payload.7z'
    try {
        foreach ($archive in @(
            @{ Offset = 34778972; Size = 171067028; Files = @('Bin/glslc.exe', 'Bin/shaderc_shared.dll') }
            @{ Offset = 251802071; Size = 2016613; Files = @('Include') }
            @{ Offset = 253818724; Size = 22927079; Files = @('Lib/vulkan-1.lib') }
        )) {
            $reader.BaseStream.Position = $archive.Offset
            [IO.File]::WriteAllBytes($payload, $reader.ReadBytes($archive.Size))
            Invoke-Checked tar.exe (@('-xf', $payload, '-C', $Sdk) + $archive.Files)
        }
    } finally {
        $reader.Dispose()
        if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload }
    }
}

$Work = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Work)
New-Item -ItemType Directory -Force -Path $Work | Out-Null
$cmake = Get-VerifiedArchive 'cmake-3.31.6-windows-x86_64.zip' `
    'https://github.com/Kitware/CMake/releases/download/v3.31.6/cmake-3.31.6-windows-x86_64.zip' `
    'd163cd3ab4959b0a53fa8988f2ddbd2e6c501658201e6a154386bad9dbe4f836'
$ninja = Get-VerifiedArchive 'ninja-1.12.1-win.zip' `
    'https://github.com/ninja-build/ninja/releases/download/v1.12.1/ninja-win.zip' `
    'f550fec705b6d6ff58f2db3c374c2277a37691678d6aba463adcbb129108467a'
$vulkan = Get-VerifiedArchive 'vulkansdk-windows-X64-1.4.370.0.exe' `
    'https://sdk.lunarg.com/sdk/download/1.4.370.0/windows/vulkansdk-windows-X64-1.4.370.0.exe' `
    '05b984f7279c82b5e4cee9db326ade1f759230fa07a37f5f1f486f158f3a4102'
$spirvRevision = 'fb1379425b16e58dcbdda7be0f8604a7f5cdce78'
$spirv = Get-VerifiedArchive "SPIRV-Headers-$spirvRevision.tar.gz" `
    "https://codeload.github.com/KhronosGroup/SPIRV-Headers/tar.gz/$spirvRevision" `
    '392a1bdee677e72186fa1bebca50231bc66a3c266ea3288a8aec5f2ff61e0074'

# Reuse verified archives and recreate their working trees.
$tools = Join-Path $Work 'tools'
if (Test-Path -LiteralPath $tools) { Remove-Item -LiteralPath $tools -Recurse -Force }
$sdk = Join-Path $tools 'VulkanSDK'
$ninjaDir = Join-Path $tools 'ninja'
New-Item -ItemType Directory -Force -Path $sdk, $ninjaDir | Out-Null
Invoke-Checked tar.exe @('-xf', $cmake, '-C', $tools)
Invoke-Checked tar.exe @('-xf', $ninja, '-C', $ninjaDir)
Invoke-Checked tar.exe @('-xf', $spirv, '-C', $tools)
Expand-VulkanSdk $vulkan $sdk

$env:PATH = "$(Join-Path $tools 'cmake-3.31.6-windows-x86_64/bin');$ninjaDir;$(Join-Path $sdk 'Bin');$env:PATH"
$env:VULKAN_SDK = $sdk
$env:CC = 'cl'
$env:CXX = 'cl'
$spirvBuild = Join-Path $tools 'spirv-build'
$spirvPrefix = Join-Path $tools 'spirv'
Invoke-Checked cmake @('-G', 'Ninja', '-S', (Join-Path $tools "SPIRV-Headers-$spirvRevision"),
    '-B', $spirvBuild, '-DSPIRV_HEADERS_ENABLE_TESTS=OFF', "-DCMAKE_INSTALL_PREFIX=$spirvPrefix")
Invoke-Checked cmake @('--install', $spirvBuild)
$env:CMAKE_PREFIX_PATH = $spirvPrefix

Invoke-Checked cargo @('xtask', 'build-nllb', '--work', (Join-Path $Work 'nllb'))
Invoke-Checked cargo @('xtask', 'build-whisper', '--work', (Join-Path $Work 'whisper'))
