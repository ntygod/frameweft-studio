# PowerShell 7, Rust windows-gnu x64 and a MinGW-w64 toolchain.
[CmdletBinding()]
param(
    [string]$Toolchain,
    [string]$FFmpegDir,
    [string]$Portable,
    [string]$BuiltMedia,
    [switch]$DownloadMedia,
    [string]$Registry,
    [string]$BuildDir,
    [switch]$Test
)
$ErrorActionPreference = 'Stop'
$old = @{}
foreach ($key in 'RUSTUP_HOME','CARGO_HOME','CARGO_TARGET_DIR','RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','PATH','FRAMEWEFT_FFMPEG_DIR','FRAMEWEFT_DATA') {
    $old[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
}
if (@($FFmpegDir,$Portable,$BuiltMedia,$DownloadMedia.IsPresent | Where-Object {$_}).Count -gt 1) { throw 'Choose one media source.' }
if ($BuiltMedia) { $BuiltMedia=(Resolve-Path -LiteralPath $BuiltMedia).Path }
if ($Registry) { $Registry=(Resolve-Path -LiteralPath $Registry).Path }
if ($BuildDir) { $BuildDir=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($BuildDir) }
if ($Toolchain) { $Toolchain=(Resolve-Path -LiteralPath $Toolchain).Path }
if ($FFmpegDir) { $FFmpegDir=(Resolve-Path -LiteralPath $FFmpegDir).Path }
if ($Portable) { $Portable=(Resolve-Path -LiteralPath $Portable).Path }
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($Toolchain) {
        $env:RUSTUP_HOME = Join-Path $Toolchain 'rustup'
        $env:CARGO_HOME = Join-Path $Toolchain 'cargo'
        $env:PATH = "$Toolchain\w64devkit\bin;$Toolchain\cargo\bin;$env:PATH"
    }
    $triple = 'x86_64-pc-windows-gnu'
    if ("host: $triple" -notin (rustc -vV)) {throw "Expected Rust host $triple"}
    $dir = Join-Path $PWD '.ai-work/deep/windows'
    if ($BuiltMedia -or ($Portable -and (Test-Path -LiteralPath "$Portable/licenses/FFmpeg/imports.txt"))) {
        $dir += '-open'
    }
    if ($BuildDir) { $dir = $BuildDir }
    if ($DownloadMedia) {
        $FFmpegDir = & "$PSScriptRoot/prepare-media.ps1" -Download -Destination "$dir/media"
    }
    $env:CARGO_TARGET_DIR = Join-Path $dir 'target'
    $release = Join-Path $env:CARGO_TARGET_DIR 'release'
    # GNU ld otherwise records the time of the link in the PE header.
    $flags = @('-Clink-self-contained=yes','-Cforce-frame-pointers=yes','-Clink-arg=-Wl,--no-insert-timestamp',"--remap-path-prefix=$($PWD.Path)=/frameweft")
    if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/cargo" }
    $flags += "--remap-path-prefix=$HOME=/home/build"
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    # The optional OpenBuild archive contains a Cargo local registry. No global
    # configuration changes and no network fallback for missing inputs.
    $cg=@()
    if(!$Registry){ $Registry=Join-Path $PWD 'sources/cargo' }
    elseif(!(Test-Path -LiteralPath "$Registry/index")){throw 'Missing registry index'}
    if(Test-Path -LiteralPath "$registry/index"){
        $path=$registry.Replace('\','/')
        $cg=@('--offline','--config','source.crates-io.replace-with="frameweft"','--config',('source.frameweft.local-registry="'+$path+'"'))
    }
    $metadata = cargo @cg metadata --locked --format-version=1 --filter-platform $triple
    if ($LASTEXITCODE) { throw 'cargo metadata failed' }
    $packages = ($metadata | ConvertFrom-Json -AsHashtable).packages
    if ($cg.Count) {
        # Cargo names a local registry's cache after a hash of its absolute
        # path. Remap that last component too, including in panic locations.
        $sources = $packages | Where-Object source -Like 'registry+*' |
            ForEach-Object { Split-Path -Parent (Split-Path -Parent $_.manifest_path) } |
            Sort-Object -Unique
        foreach ($cache in $sources) { $flags += "--remap-path-prefix=$cache=/cargo/registry/src" }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    }
    cargo @cg build --release --locked --bin Frameweft --bin fw
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    # metadata contains local build paths and never goes into the package.
    $metadata | Set-Content -LiteralPath "$dir/meta.json" -Encoding utf8NoBOM
    $wv = $packages | Where-Object name -eq 'webview2-com-sys'
    $loader = Join-Path (Split-Path -Parent $wv.manifest_path) 'x64\WebView2Loader.dll'
    Copy-Item -LiteralPath $loader -Destination "$release/WebView2Loader.dll" -Force
    & "$PSScriptRoot/stage-example.ps1" -Destination $release | Out-Null
    if ($BuiltMedia) {
        & "$PSScriptRoot/restore-runtime.ps1" -BuiltMedia $BuiltMedia -Release $release
    } elseif ($FFmpegDir) {
        & "$PSScriptRoot/restore-runtime.ps1" -FFmpegDir $FFmpegDir -Release $release
    } elseif ($Portable) {
        & "$PSScriptRoot/restore-runtime.ps1" -Portable $Portable -Release $release
    } else {
        Write-Output 'Built app only. Supply -BuiltMedia, -Portable or -FFmpegDir to include the media runtime.'
    }
    if ($Test) {
        $env:FRAMEWEFT_DATA=Join-Path $dir 'test-profile'
        $env:FRAMEWEFT_FFMPEG_DIR=Join-Path $release 'bin'
        cargo @cg test --locked --release --workspace --lib --test client --test dialogue --test edit_core --test retime --test objects --test frame_set
        if ($LASTEXITCODE) { throw 'cargo test failed' }
    }
    Write-Output "Built desktop and CLI in $release"
} finally {
    Pop-Location
    foreach ($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key,$old[$key],'Process') }
}
