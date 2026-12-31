# Only the nine pinned media components. Do not copy an entire installation.
[CmdletBinding()]
param(
    [Parameter(Mandatory,ParameterSetName='Portable')][string]$Portable,
    [Parameter(Mandatory,ParameterSetName='Media')][string]$FFmpegDir,
    [Parameter(Mandatory,ParameterSetName='Built')][string]$BuiltMedia,
    [string]$Release=(Join-Path $PSScriptRoot '../.ai-work/deep/windows/target/release')
)
$ErrorActionPreference='Stop'
$manifest="$PSScriptRoot/runtime.sha256"
if($BuiltMedia){
    $from=Join-Path $BuiltMedia 'bin'
    $manifest=Join-Path $BuiltMedia 'runtime.sha256'
} elseif($Portable) {
    $from=Join-Path $Portable 'bin'
    if(Test-Path -LiteralPath "$Portable/licenses/FFmpeg/imports.txt"){$manifest="$PSScriptRoot/open/runtime.sha256"}
} else {$from=$FFmpegDir}
# A rebuild may change hashes, never the ABI or the set of binaries.
$names=@(Get-Content -LiteralPath "$PSScriptRoot/runtime.sha256" | ForEach-Object {($_ -split '  ')[1]})
$lines=Get-Content -LiteralPath $manifest
$actual=@($lines | ForEach-Object {($_ -split '  ')[1]})
if($actual.Count -ne $names.Count -or (Compare-Object $names $actual)){throw 'Wrong media file set'}
$target=Join-Path (Resolve-Path -LiteralPath $Release).Path 'bin'
$pending=@()
foreach ($line in $lines) {
    if ($line -notmatch '^([0-9a-f]{64})  bin/([a-z0-9_-]+\.(dll|exe))$') {throw 'Unexpected dependency entry'}
    $sha=$Matches[1]; $name=$Matches[2]
    $src=Join-Path $from $name
    $dst=Join-Path $target $name
    if ((Get-FileHash -LiteralPath $src).Hash -ne $sha) {throw "Dependency hash mismatch $name"}
    if (Test-Path -LiteralPath $dst) {
        if ((Get-FileHash -LiteralPath $dst).Hash -ne $sha) {throw "Use a clean build folder. Existing file differs $name"}
    } else { $pending+=@{From=$src; To=$dst} }
}
[void][System.IO.Directory]::CreateDirectory($target)
foreach ($file in $pending) { [System.IO.File]::Copy($file.From,$file.To,$false) }
Write-Output "FFmpeg 9.1 shared runtime verified. Added $($pending.Count) files."
