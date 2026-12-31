# Media inputs use the verified upstream archives, not re-packed build trees.
. "$PSScriptRoot/inputs.ps1"
. "$PSScriptRoot/registry.ps1"

function Copy-OpenNotices([string]$Work,[string]$LicenseDir) {
    foreach($e in (Get-Content -Raw -LiteralPath "$PSScriptRoot/sources.json" | ConvertFrom-Json)) {
        if(!$e.notices){continue}
        $folder=Join-Path $LicenseDir $e.src
        [void][IO.Directory]::CreateDirectory($folder)
        foreach($pattern in $e.notices) {
            $files=Get-ChildItem -Path (Join-Path "$Work/src/$($e.src)" $pattern) -File
            if(!$files){throw "Missing $pattern"}
            foreach($f in $files){Copy-Item -LiteralPath $f.FullName -Destination $folder}
        }
    }
    Copy-Item -LiteralPath "$Work/runtime/runtime.sha256","$Work/runtime/imports.txt","$PSScriptRoot/sources.json" -Destination $LicenseDir
    # The portable app ships the notices without the source tree's build and test guides.
    $guide = Get-Content -LiteralPath "$PSScriptRoot/README.md" -Raw
    $guide.Replace('](../../', '](https://github.com/ntygod/frameweft-studio/blob/main/') |
        Set-Content -LiteralPath "$LicenseDir/OpenBuild.md" -NoNewline -Encoding utf8NoBOM
}

function Add-OpenSources([string]$Zip,[string]$Prefix,[string]$Root,[string]$Cache,[string]$Work,[string]$CargoHome,[object[]]$Packages,[string]$Notices,[string]$Registry) {
    $entries=Read-MediaInputs $Cache -SourceOnly
    if(!$Registry){$Registry=Join-Path $Work 'source-kit/sources/cargo'}
    # Only the verified, emitted paths enter the source ZIP.
    $written=Write-LockedRegistry $Root $CargoHome $Packages $registry
    $stream=[IO.Compression.ZipFile]::Open($Zip,[IO.Compression.ZipArchiveMode]::Update)
    try {
        $target=$Prefix+'sources/'
        foreach($e in $entries){
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($stream,(Join-Path $Cache $e.file),$target+'media/'+$e.file,[IO.Compression.CompressionLevel]::NoCompression)
        }
        foreach($f in $written){
            $part=[IO.Path]::GetRelativePath($registry,$f).Replace('\','/')
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($stream,$f,$target+'cargo/'+$part)
        }
        foreach($name in 'LICENSE.txt','NOTICE.txt'){
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($stream,"$Notices/WebView2/$name",$target+'WebView2/'+$name)
        }
        foreach($name in 'config.h','config_components.h'){
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($stream,"$Work/src/FFmpeg-74e4393595/$name",$target+'reference/'+$name)
        }
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($stream,"$Notices/Rust/INDEX.tsv",$target+'Rust.tsv')
    } finally { $stream.Dispose() }
}
