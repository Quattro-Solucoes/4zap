# Builds the Windows x64 installer in the repository's windows folder.
# Requires Rust, the MSVC build tools, CMake, Perl, and a .NET SDK.
$ErrorActionPreference = 'Stop'

function Invoke-BuildCommand {
    param([string]$Program, [string[]]$CommandArguments)

    & $Program @CommandArguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program failed (exit code $LASTEXITCODE)."
    }
}

$target = 'x86_64-pc-windows-msvc'
$wixVersion = '5.0.2'
$extension = 'WixToolset.Util.wixext'
$windowsPackaging = Join-Path $PSScriptRoot 'packaging\windows'

Push-Location -LiteralPath $PSScriptRoot
try {
    if (-not (Get-Command dotnet -CommandType Application -ErrorAction SilentlyContinue) -or
        -not (Invoke-BuildCommand dotnet @('--list-sdks'))) {
        throw 'Install the .NET SDK and open a new PowerShell session. Run: winget install --id Microsoft.DotNet.SDK.10 --exact'
    }

    $metadata = Invoke-BuildCommand cargo @('metadata', '--locked', '--no-deps', '--format-version', '1') |
        ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -EQ 'zapfast').version
    $msiVersion = ($version -split '[-+]', 2)[0]
    $outputDirectory = Join-Path $PSScriptRoot 'windows'
    $installer = Join-Path $outputDirectory "zapfast-v$version-$target.msi"

    $work = (New-Item -ItemType Directory -Force (Join-Path $PSScriptRoot 'dist')).FullName
    $wixDirectory = (New-Item -ItemType Directory -Force (Join-Path $work "wix-$wixVersion")).FullName
    $nugetConfig = Join-Path $wixDirectory 'NuGet.Config'
    @'
<configuration>
  <packageSources>
    <clear />
    <add key="nuget.org" value="https://api.nuget.org/v3/index.json" />
  </packageSources>
</configuration>
'@ | Set-Content -LiteralPath $nugetConfig -Encoding UTF8

    $wix = Join-Path $wixDirectory 'wix.exe'
    if (-not (Test-Path -LiteralPath $wix -PathType Leaf)) {
        Invoke-BuildCommand dotnet @('tool', 'install', 'wix', '--version', $wixVersion,
            '--tool-path', $wixDirectory, '--configfile', $nugetConfig)
    }

    Push-Location -LiteralPath $wixDirectory
    try {
        $extensionDll = ".wix\extensions\$extension\$wixVersion\wixext5\$extension.dll"
        if (-not (Test-Path -LiteralPath $extensionDll -PathType Leaf)) {
            Invoke-BuildCommand $wix @('extension', 'add', "$extension/$wixVersion")
        }
    } finally {
        Pop-Location
    }

    Invoke-BuildCommand rustup @('target', 'add', $target)
    Invoke-BuildCommand cargo @('build', '--locked', '--release', '--target', $target)

    $stage = (New-Item -ItemType Directory (Join-Path $work "windows-msi-$([guid]::NewGuid())")).FullName
    try {
        $binary = Join-Path $metadata.target_directory "$target\release\zapfast.exe"
        Copy-Item -LiteralPath $binary, 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.md', `
            (Join-Path $windowsPackaging 'zapfast-installer.txt') -Destination $stage

        $msi = Join-Path $stage 'zapfast.msi'
        Invoke-BuildCommand $wix @('build', (Join-Path $windowsPackaging 'zapfast.wxs'),
            '-arch', 'x64', '-ext', (Join-Path $wixDirectory $extensionDll),
            '-d', "Version=$msiVersion", '-d', "SourceDir=$stage", '-pdbtype', 'none', '-o', $msi)
        New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null
        Move-Item -LiteralPath $msi -Destination $installer -Force
        Write-Host "Installer created: $installer"
    } finally {
        if ((Split-Path -Parent (Resolve-Path -LiteralPath $stage).ProviderPath) -eq $work) {
            Remove-Item -LiteralPath $stage -Recurse -Force
        }
    }
} finally {
    Pop-Location
}
