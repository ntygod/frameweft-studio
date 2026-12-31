# Local research builds only. Supply the already unpacked, pinned wheel's
# av.libs directory, or an equivalent layout with matching library versions.
param(
    [Parameter(Mandatory=$true)][string]$AvLibs,
    [string]$Build='.ai-work/studio/target/release'
)
$ErrorActionPreference='Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $src=(Resolve-Path -LiteralPath $AvLibs).Path
    foreach ($name in 'avcodec-63-*.dll','avformat-63-*.dll','swscale-10-*.dll','avutil-61-*.dll'){
        if(@(Get-ChildItem -LiteralPath $src -File -Filter $name).Count -ne 1){throw "Missing or ambiguous $name"}
    }
    $dest=Join-Path (Resolve-Path -LiteralPath $Build).Path 'bin/av'
    if (!(Test-Path -LiteralPath $dest)) {New-Item -Type Directory -Path $dest|Out-Null}
    foreach($file in Get-ChildItem -LiteralPath $src -File -Filter '*.dll'){
        $to=Join-Path $dest $file.Name
        if(!(Test-Path -LiteralPath $to)){Copy-Item -LiteralPath $file.FullName -Destination $to}
    }
    $engines=& (Join-Path $Build 'fw.exe') engines | ConvertFrom-Json
    if(!$engines.nativeDecoder){throw 'The four expected ABI versions are unavailable. Falling back to the FFmpeg process.'}
    $engines|Select-Object nativeDecoder,d3d11Affine
}finally{Pop-Location}
