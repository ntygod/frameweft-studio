# Staging for Windows development. The portable distribution uses OpenBuild.
[CmdletBinding(DefaultParameterSetName='Archive')]
param(
    [Parameter(Mandatory, ParameterSetName='Archive')][string]$Archive,
    [Parameter(Mandatory, ParameterSetName='Download')][switch]$Download,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
$name = 'ffmpeg-9.1-full_build-shared'
$expected = '6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7'
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
[void][IO.Directory]::CreateDirectory($dest)
if ($Download) { $Archive = Join-Path $dest "$name.7z" }
$fetch = $Download -and !(Test-Path -LiteralPath $Archive -PathType Leaf)
$inputFile = $Archive
if ($fetch) {
    $url = "https://www.gyan.dev/ffmpeg/builds/packages/$name.7z"
    $inputFile = "$Archive.partial"
    Write-Host "Downloading $url"
    Invoke-WebRequest -Uri $url -OutFile $inputFile
}
if ((Get-FileHash -LiteralPath $inputFile).Hash -ne $expected) {
    throw "Expected $name.7z with SHA-256 $expected. Check $inputFile"
}
if ($fetch) { Move-Item -LiteralPath $inputFile -Destination $Archive }

# Use Windows' libarchive. w64devkit also ships a tar.exe, without 7z support.
$tar = Join-Path $env:SystemRoot 'System32/tar.exe'
& $tar -xf $Archive -C $dest "$name/bin" "$name/include"
if ($LASTEXITCODE) { throw "Cannot extract $name. Use 7-Zip and pass the bin directory to build.ps1 -FFmpegDir." }
$media = Join-Path $dest $name
$probe = Join-Path $dest 'av-layout.exe'
& gcc "-I$media/include" "$PSScriptRoot/av-layout.c" -o $probe
if ($LASTEXITCODE) { throw 'Compiling the FFmpeg layout probe failed.' }
$actual = & $probe
if ($LASTEXITCODE) { throw 'Running the FFmpeg layout probe failed.' }
$diff = Compare-Object (Get-Content -LiteralPath "$PSScriptRoot/av-layout.txt") $actual -SyncWindow 0
if ($diff) { throw "Unexpected FFmpeg layout: $($diff | Out-String)" }
Write-Output (Join-Path $media 'bin')
