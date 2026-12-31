#requires -Version 7.2
# Run in a new pwsh process. Does not alter the user's PATH, install packages,
# use an existing media runtime or require administrator mode.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Cache,
    [Parameter(Mandatory)][string]$W64,
    [string]$Work=(Join-Path $PSScriptRoot '../../.ai-work/deep/openbuild'),
    [string]$GitRoot,
    [string]$Python='python.exe',
    [ValidateRange(1,64)][int]$Jobs=[Math]::Min(16,[Environment]::ProcessorCount),
    [switch]$Fetch
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/inputs.ps1"
$OpenDir=$PSScriptRoot
$b=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Work)
$cache=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Cache)
$w=(Resolve-Path -LiteralPath $W64).Path
if(!$GitRoot){$GitRoot=Split-Path -Parent (Split-Path -Parent (Get-Command git.exe).Source)}
$gitroot=(Resolve-Path -LiteralPath $GitRoot).Path
$Python=(Get-Command -Name $Python -CommandType Application|Select-Object -First 1).Source
foreach($file in "$gitroot/usr/bin/bash.exe","$w/bin/gcc.exe","$w/bin/cmake.exe","$w/bin/ninja.exe",$Python) {
    if(!(Test-Path -LiteralPath $file -PathType Leaf)){throw "Required build tool not found: $file"}
}
if($b -match '[^\x21-\x7e]' -or $b -match '[#%$&]'){throw 'Choose a short ASCII -Work path without spaces for GNU configure, make and pkg-config.'}
if((Test-Path -LiteralPath $b) -and (Get-ChildItem -Force -LiteralPath $b)){throw 'Use a fresh -Work path. The cache can be shared.'}
$entries=Read-MediaInputs $Cache -Fetch:$Fetch
foreach($dir in "$b/src","$b/kit") { [void][IO.Directory]::CreateDirectory($dir) }
$tar="$env:SystemRoot/System32/tar.exe"
foreach($e in $entries){
    $archive=Join-Path $Cache $e.file
    if($e.extractTool) {
        & $tar -xf $archive -C "$b/kit" --strip-components=2 $e.extractTool
    } else {
        # The zimg examples contain symlinks that need privileges on Windows.
        # No example code enters the library.
        & $tar -xf $archive -C "$b/src" --exclude '*/doc/example/misc/*'
    }
    if($LASTEXITCODE){throw "Cannot extract $archive (use bsdtar with xz and zstd support)."}
}

$save=@{}
$keys='PATH','HOME','USERPROFILE','TMP','TEMP','LC_ALL','MAKEFLAGS','MSYSTEM','CHERE_INVOKING',
      'GIT_CONFIG_NOSYSTEM','GIT_CONFIG_GLOBAL','SOURCE_DATE_EPOCH','PKG_CONFIG_LIBDIR','PKG_CONFIG_PATH',
      'PKG_CONFIG_SYSTEM_LIBRARY_PATH','CC','CXX','CFLAGS','CXXFLAGS','CPPFLAGS','LDFLAGS','JOBS',
      'CPATH','LIBRARY_PATH','C_INCLUDE_PATH','CPLUS_INCLUDE_PATH','CMAKE_PREFIX_PATH','PKG_CONFIG','AR','LD','AS','NASM'
foreach($key in $keys){$save[$key]=[Environment]::GetEnvironmentVariable($key,'Process')}

function Invoke-Stage([string]$Name,[string]$Exe,[string[]]$Params) {
 $log="$b/build/$Name.log"
 & $Exe @Params *> $log
 if($LASTEXITCODE){Get-Content -LiteralPath $log|Select-String -Pattern 'error:|CMake Error|FAILED|not found'|Select-Object -First 4|ForEach-Object Line;Get-Content -LiteralPath $log -Tail 8;throw "$Name failed"}
 Write-Host "$Name complete"
}

function Write-Pkg([string]$Name,[string]$Version,[string]$Libs) {
 $pre="$b/prefix".Replace('\','/')
 @("prefix=$pre","libdir=$pre/lib","includedir=$pre/include","Name: $Name","Description: $Name static for Windows x64","Version: $Version","Libs: -L$pre/lib $Libs","Cflags: -I$pre/include")|Set-Content -Encoding ascii -LiteralPath "$b/prefix/lib/pkgconfig/$Name.pc"
}

Push-Location -LiteralPath $b
try{
    foreach($key in $keys|Where-Object {$_ -notin 'PATH','TEMP','TMP','USERPROFILE','HOME'}){
        [Environment]::SetEnvironmentVariable($key,$null,'Process')
    }
    $env:GIT_CONFIG_NOSYSTEM='1'
    $env:GIT_CONFIG_GLOBAL='NUL'
    $env:PATH="$b\kit;$w\bin;$gitroot\cmd;$env:WINDIR\system32;$env:WINDIR"
    $env:HOME="$b\home"
    $env:USERPROFILE=$env:HOME
    $env:TMP="$b\tmp"
    $env:TEMP=$env:TMP
    foreach($dir in $env:TEMP,$env:HOME,"$b/build","$b/prefix/lib/pkgconfig","$b/prefix/include"){[void][IO.Directory]::CreateDirectory($dir)}
    $env:LC_ALL='C'
    $env:SOURCE_DATE_EPOCH='1704067200'
    $env:PKG_CONFIG_LIBDIR="$b/prefix/lib/pkgconfig".Replace('\','/')
    $env:PKG_CONFIG_PATH=''
    $env:PKG_CONFIG_SYSTEM_LIBRARY_PATH=''
    $env:CFLAGS="-O3 -ffile-prefix-map=$($b.Replace('\','/'))=. -ffile-prefix-map=$b=."
    $env:CXXFLAGS=$env:CFLAGS
    $env:LDFLAGS='-static-libgcc -static-libstdc++ -Wl,--no-insert-timestamp'

    $zl="$b/src/zlib-1.4"
    $zb="$b/build/zlib"
    [void][IO.Directory]::CreateDirectory($zb)
    Push-Location $zb
    try{
     $src=@('adler32','compress','crc32','deflate','gzclose','gzlib','gzread','gzwrite','infback','inffast','inflate','inftrees','trees','uncompr','zutil')
     $units=@($src|ForEach-Object {"$zl/$_.c"})
     $obj=@($src|ForEach-Object {"$_.o"})
     Invoke-Stage zlib gcc (@('-O3','-c')+$units)
     Invoke-Stage zlib-archive ar (@('rcs',"$b/prefix/lib/libz.a")+$obj)
     # The MSYS2 NASM binary needs zlib1.dll at build time only.
     Invoke-Stage zlib-host gcc (@('-shared','-static-libgcc','-Wl,--no-insert-timestamp','-o',"$b/kit/zlib1.dll")+$obj)
     Copy-Item -LiteralPath "$zl/zlib.h","$zl/zconf.h" -Destination "$b/prefix/include"
     Write-Pkg zlib 1.4 '-lz'
     & "$b/kit/nasm.exe" -v
     if($LASTEXITCODE){throw 'NASM unavailable'}
    }finally{Pop-Location}

    $build265="$b/build/x265"
    Invoke-Stage '265-config' 'cmake' @('--fresh','-G','Ninja','-S',"$b/src/x265_4.2/source",'-B',$build265,'-DCMAKE_POLICY_VERSION_MINIMUM=3.5','-DCMAKE_BUILD_TYPE=Release',"-DCMAKE_INSTALL_PREFIX=$b/prefix",'-DENABLE_SHARED=OFF','-DENABLE_CLI=OFF','-DENABLE_ASSEMBLY=ON','-DHIGH_BIT_DEPTH=ON','-DMAIN12=OFF','-DENABLE_LIBVMAF=OFF','-DENABLE_HDR10_PLUS=OFF','-DENABLE_SVT_HEVC=OFF','-DNATIVE_BUILD=OFF','-DWARNINGS_AS_ERRORS=OFF','-DCMAKE_CXX_STANDARD=14')
    Invoke-Stage '265-compile' 'cmake' @('--build',$build265,'--parallel',"$jobs",'--target','install')

    Write-Pkg x265 '4.2' '-lx265 -lstdc++'

    $extra="$b/build/extra"
    Invoke-Stage 'extra-cfg' cmake @('-G','Ninja','-S',$OpenDir,'-B',$extra,"-DSRC:PATH=$b/src",'-DCMAKE_BUILD_TYPE=Release',"-DCMAKE_INSTALL_PREFIX=$b/prefix")
    Invoke-Stage 'extra-lib' cmake @('--build',$extra,'--parallel',"$jobs",'--target','install')
    Write-Pkg zimg '3.0.6' '-lzimg -lstdc++'
    Write-Pkg rubberband '4.0.0' '-lrubberband -lstdc++'
    Copy-Item -LiteralPath "$b/src/nv-codec-headers-n13.0.19.0/include/ffnvcodec" -Destination "$b/prefix/include" -Recurse -Force
    Write-Pkg ffnvcodec '13.0.19.0' ''

    $keepPath=$env:PATH
    $env:PATH="$b\kit;$gitroot\usr\bin;$w\bin;$env:WINDIR\System32;$env:WINDIR"

    $meson=Join-Path $b "src/meson-1.9.2/meson.py"
    $avbuild="$b/build/dav1d"
    $env:CC='gcc'; $env:CXX='g++'
    Invoke-Stage dav-config $Python @('-E','-s','-B',$meson,'setup',$avbuild,"$b/src/dav1d-1.6.0","--prefix=$b/prefix",'--libdir=lib','--default-library=static','--wrap-mode=nodownload','--buildtype=release','-Denable_asm=true','-Denable_tests=false','-Denable_tools=false','-Denable_examples=false','-Denable_docs=false')
    Invoke-Stage dav-build ninja @('-C',$avbuild,"-j$jobs",'install')
    $env:PATH=$keepPath
    $env:CC=$null; $env:CXX=$null

    $env:PATH="$b\kit;$gitroot\usr\bin;$w\bin;$env:WINDIR\system32;$env:WINDIR"
    $env:MSYSTEM='MINGW64'
    $env:CHERE_INVOKING='1'
    $env:MAKEFLAGS=''
    $env:CC='gcc'
    $env:CXX='g++'
    $env:CFLAGS='-O3'
    $env:CXXFLAGS=$env:CFLAGS
    $env:JOBS="$jobs"
    $env:PKG_CONFIG_LIBDIR="$b/prefix/lib/pkgconfig".Replace('\','/')
    $bash="$gitroot/usr/bin/bash.exe"
    # The actual shell scripts are normalized to LF even from a CRLF checkout.
    foreach($name in 'x264','ffmpeg'){
        $script=[IO.File]::ReadAllText("$OpenDir/$name.sh").Replace([string][char]13,'')
        [IO.File]::WriteAllText("$b/$name.sh",$script)
        Invoke-Stage $name $bash @('--noprofile','--norc',"./$name.sh")
    }
    & "$OpenDir/collect.ps1" -Work $b -W64 $w
} finally {
    Pop-Location
    foreach($key in $keys){[Environment]::SetEnvironmentVariable($key,$save[$key],'Process')}
}
