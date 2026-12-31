#requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Work,[Parameter(Mandatory)][string]$W64)
$ErrorActionPreference='Stop'
$b=(Resolve-Path -LiteralPath $Work).Path
$w=(Resolve-Path -LiteralPath $W64).Path
$ff="$b/src/FFmpeg-74e4393595"
$runtime="$b/runtime"
$bin="$runtime/bin"
$old=$env:PATH
try {
    [void][IO.Directory]::CreateDirectory($bin)
    # Link/load only these components. Never copy over a complete build tree.
    $files='ffmpeg.exe','ffprobe.exe','libavcodec/avcodec-63.dll','libavdevice/avdevice-63.dll',
           'libavfilter/avfilter-12.dll','libavformat/avformat-63.dll','libavutil/avutil-61.dll',
           'libswresample/swresample-7.dll','libswscale/swscale-10.dll'
    $env:PATH="$w/bin;$env:WINDIR/System32;$env:WINDIR"
    & "$w/bin/gcc.exe" "-I$ff" "$PSScriptRoot/../av-layout.c" -o "$b/build/abi.exe"
    if($LASTEXITCODE){throw 'Unable to compile ABI check.'}
    $abi=& "$b/build/abi.exe"
    if($LASTEXITCODE -or (Compare-Object (Get-Content -LiteralPath "$PSScriptRoot/../av-layout.txt") $abi -SyncWindow 0)){
        throw 'FFmpeg structure offsets differ from the Rust reader.'
    }
    $imports=foreach($file in $files){
        $path=Join-Path $ff $file
        $name=Split-Path -Leaf $file
        Copy-Item -LiteralPath $path -Destination $bin -Force
        if($name.EndsWith('.dll')){
            & "$w/bin/strip.exe" --strip-unneeded "$bin/$name"
            if($LASTEXITCODE){throw "Strip failed for $name"}
        }
        $info=& "$w/bin/objdump.exe" -p "$bin/$name"
        if($LASTEXITCODE){throw "Cannot inspect $file"}
        foreach($line in $info) {
            if($line -match 'DLL Name:\s+(\S+)'){"$name $($Matches[1])"}
        }
    }
    $imports | Sort-Object | Set-Content -LiteralPath "$runtime/imports.txt" -Encoding ascii
    $env:PATH="$env:WINDIR\system32;$env:WINDIR"
    Push-Location -LiteralPath $runtime
    try {
        $version=& "$bin/ffmpeg.exe" -version
        if($LASTEXITCODE -or !($version -match '^ffmpeg version 9\.1 ') -or !($version -match '--enable-libzimg') -or ($version -match '--enable-nonfree')){throw 'Wrong FFmpeg build.'}
        & "$bin/ffprobe.exe" -version | Out-Null
        if($LASTEXITCODE){throw 'ffprobe cannot load the media runtime.'}
        $version | Set-Content -LiteralPath "$runtime/build.txt" -Encoding utf8NoBOM
    } finally { Pop-Location }
    $hashes=foreach($file in $files){
        $name=Split-Path -Leaf $file
        (Get-FileHash -LiteralPath "$bin/$name").Hash.ToLowerInvariant()+'  bin/'+$name
    }
    $hashes | Sort-Object {($_ -split '  ')[1]} | Set-Content -LiteralPath "$runtime/runtime.sha256" -Encoding ascii
    Write-Host "OpenBuild runtime in $runtime"
} finally { $env:PATH=$old }
