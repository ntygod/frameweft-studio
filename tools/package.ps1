# PowerShell 7. Stage a local build from explicit inputs into a NEW directory.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Out,
    [string]$BuildDir,
    [Parameter(ParameterSetName='Open')][string]$WebViewNotices,
    [Parameter(Mandatory,ParameterSetName='Gyan')][string]$FFmpeg,
    [Parameter(Mandatory,ParameterSetName='Gyan')][string]$FFmpegSource,
    [Parameter(Mandatory,ParameterSetName='Open')][string]$OpenWork,
    [Parameter(ParameterSetName='Open')][string]$SourceCache,
    [Parameter(ParameterSetName='Open')][string]$CargoHome,
    [Parameter(Mandatory,ParameterSetName='Gyan')]
    [Parameter(ParameterSetName='Open')][string]$WebViewPackage,
    [Parameter(Mandatory)][string]$RustDoc,
    [Parameter(Mandatory)][string]$MinGWLicense,
    [switch]$ArchiveSource
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath "$PSScriptRoot/..").Path
$work="$root/.ai-work/deep/windows"
$openBuild=$PSCmdlet.ParameterSetName -eq 'Open'
$manifest=Get-Content -LiteralPath "$root/Cargo.toml" -Raw
$versionText=[regex]::Match($manifest,'(?m)^version\s*=\s*"([\d.]+)"').Groups[1].Value
$label="Frameweft-$versionText"
$appName='Frameweft'
if ($openBuild) {
    . "$PSScriptRoot/open/bundle.ps1"
    $work+='-open'
    $label+='-Open'
    $appName+='-Open'
    $OpenWork=(Resolve-Path -LiteralPath $OpenWork).Path
    if ($ArchiveSource) {
        if(!$SourceCache -or !$CargoHome){throw 'Supply -SourceCache and -CargoHome for OpenBuild source archives.'}
        $SourceCache=(Resolve-Path -LiteralPath $SourceCache).Path
        $CargoHome=(Resolve-Path -LiteralPath $CargoHome).Path
    }
}
if($BuildDir){$work=(Resolve-Path -LiteralPath $BuildDir).Path}
$release="$work/target/release"
$Out=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
if (Test-Path -LiteralPath $Out) { throw 'Choose a new output directory.' }
$packages=(Get-Content -LiteralPath "$work/meta.json" -Raw | ConvertFrom-Json -AsHashtable).packages
$version=($packages | Where-Object name -eq 'frameweft').version
if($version -ne $versionText){throw "Run tools/build.ps1 for $versionText first."}
$revision='local build'
if(Test-Path -LiteralPath "$root/.git") {
    $revision=git -C $root rev-parse --verify HEAD
    if($LASTEXITCODE){throw 'Unable to identify checkout.'}
    if(git -C $root status --porcelain --untracked-files=normal){throw 'Commit the changes before packaging.'}
} elseif ($ArchiveSource) { throw 'Source archive requires a Git checkout.' }
function Test-PinnedInput([string]$File,[string]$Digest) {
    if((Get-FileHash -LiteralPath $File).Hash -ne $Digest){throw "Unexpected file content in $(Split-Path -Leaf $File)"}
}
if(!$WebViewNotices){$WebViewNotices="$root/sources/WebView2"}
if($WebViewPackage) {
    Test-PinnedInput $WebViewPackage '911A472128C82AC8BAA0C486C23342CC9DD6E7DC50D754E676726642CA065C60'
} elseif(!$openBuild -or !(Test-Path -LiteralPath "$WebViewNotices/NOTICE.txt")){
    throw 'Supply -WebViewPackage or use the OpenBuild source bundle with the matching SDK notices.'
}
if(!$openBuild){Test-PinnedInput $FFmpegSource '5AFDABF98FC1D7CBD7CE04CE4DAA682AAB837C51634B545EAFC656AF49039B7B'}
Test-PinnedInput "$release/WebView2Loader.dll" '8427B1FC58EC707813E5C0A51EB5D69397BB333250A7B891BE4D3B123F1E0F1C'
if(!$openBuild -and !(Select-String -LiteralPath "$FFmpeg/README.txt" -SimpleMatch '74e4393595' -Quiet)){throw 'Expected FFmpeg 9.1-full_build-shared.'}
$app="$Out/$appName"
$lic="$app/licenses"
foreach ($sub in 'FFmpeg','Rust','Rust/std','WebView2','Fonts'){
    [void][IO.Directory]::CreateDirectory("$lic/$sub")
}
foreach ($exe in 'Frameweft.exe','fw.exe'){
    if((Get-Item -LiteralPath "$release/$exe").VersionInfo.ProductVersion -ne $version){throw "Version mismatch $exe"}
    Copy-Item -LiteralPath "$release/$exe" -Destination $app
}
if($openBuild){
    & "$PSScriptRoot/restore-runtime.ps1" -BuiltMedia "$OpenWork/runtime" -Release $app
} else {
    & "$PSScriptRoot/restore-runtime.ps1" -FFmpegDir "$FFmpeg/bin" -Release $app
}
Copy-Item -LiteralPath "$root/LICENSE","$root/THIRD_PARTY.md" -Destination $app
Copy-Item -LiteralPath "$root/ui/fonts/Inter-OFL.txt","$root/ui/fonts/Mono-OFL.txt","$root/src/compose/fonts/cinzel-OFL.txt" -Destination "$lic/Fonts"
Copy-Item -LiteralPath "$root/快速入门.md" -Destination "$app/开始使用.md"
$exampleFiles=@(& "$PSScriptRoot/stage-example.ps1" -Destination $app)
# Keep offline guides, their examples and the checks linked from those guides together.
$workflowFiles=@(
    'docs/Studio.md','docs/Surface.md','docs/Screens.md','docs/Foreground.md','docs/Editions.md',
    'docs/Collection.md','docs/Mixed.md','docs/Workflow.md','docs/Agent.md','docs/Restore.md','docs/Review.md',
    'docs/Field.md','docs/Playback.md','docs/RestorationQuality.md','docs/RepairReview.md',
    'docs/OverlaySeparation.md','docs/images/boat.png','src/review/workflow.schema.json',
    'clients/python/frameweft.py','clients/typescript/frameweft.ts','examples/meridian.py',
    'examples/studio/headlines-task.json','examples/studio/mixed-task.json','examples/studio/pier-task.json',
    'examples/studio/workflow.py','examples/studio/workflow.ts','examples/studio/handoff.py',
    'examples/studio/handoff.ts','examples/studio/editions.py','examples/studio/recover.py','examples/studio/redesign.py',
    'tests/field_prints.py','tests/field_prints.json','tests/field_station.py','tests/field_occlusion.py',
    'tests/edit_controls.py','tests/readback_votes.py','tests/field_detail.py','tests/field_displays.py',
    'tests/station_board.py','tests/restoration_quality.py','tests/restoration_quality.json',
    'tests/review_priority.py','tests/title_fit.py','tests/title_glare.py','tests/recut_caption.py',
    'tests/recut_revisions.py','tests/example_search.py','tests/direct_scope.py','tests/overlay_footage.py',
    'tests/overlay_spaces.py','tests/field_rail.py','tests/perspective_text.py','tests/clock_media.py',
    'tests/field_type.py','tests/pier_recut.py','tests/surface_foreground.py','tests/continuity.py',
    'tests/screen.py','tests/painted_number.py','tests/street_sign.py','tests/soft_print.py',
    'tests/studio_span.py','tests/studio_versions.py','tests/studio_ui.cjs','tests/studio_ui.ps1')
foreach($file in $workflowFiles){
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent "$app/$file"))
    Copy-Item -LiteralPath "$root/$file" -Destination "$app/$file"
}
if($openBuild){
    Copy-Item -LiteralPath "$PSScriptRoot/open/开始使用.md" -Destination "$Out/开始使用.md"
} else {
    "完整解压 $label-win64.zip，打开 $appName/Frameweft.exe。操作指南和示例入口见 [$appName/开始使用.md]($appName/开始使用.md)。" |
        Set-Content -LiteralPath "$Out/开始使用.md" -Encoding utf8NoBOM
}
@("$appName $version Windows x64",$revision) | Set-Content -LiteralPath "$app/VERSION.txt" -Encoding utf8NoBOM

if($openBuild){
    Copy-OpenNotices $OpenWork "$lic/FFmpeg"
} else {
    Copy-Item -LiteralPath "$FFmpeg/LICENSE","$FFmpeg/README.txt","$PSScriptRoot/runtime.sha256" -Destination "$lic/FFmpeg"
    Copy-Item -LiteralPath $FFmpegSource -Destination "$lic/FFmpeg/ffmpeg-74e4393595.tar.gz"
}
$info=& "$app/bin/ffmpeg.exe" -version
if ($LASTEXITCODE -or ($info -match '--enable-nonfree') -or !($info -match '--enable-gpl.*--enable-version3|--enable-version3.*--enable-gpl')){throw 'Unexpected media configuration.'}
$info | Set-Content -LiteralPath "$lic/FFmpeg/build.txt" -Encoding utf8NoBOM
if($WebViewPackage) {
    $nuget=[IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $WebViewPackage).Path)
    try {
        foreach ($name in 'LICENSE.txt','NOTICE.txt','build/native/x64/WebView2Loader.dll'){
            $dest=if($name.EndsWith('.dll')){"$app/WebView2Loader.dll"}else{"$lic/WebView2/$name"}
            [IO.Compression.ZipFileExtensions]::ExtractToFile($nuget.GetEntry($name),$dest)
        }
    } finally { $nuget.Dispose() }
} else {
    # webview2-com-sys supplies the same Microsoft DLL in the locked Cargo
    # registry. Use the matching notices from the SDK archived alongside it.
    Copy-Item -LiteralPath "$release/WebView2Loader.dll" -Destination $app
    Copy-Item -LiteralPath "$WebViewNotices/LICENSE.txt","$WebViewNotices/NOTICE.txt" -Destination "$lic/WebView2"
}
Test-PinnedInput "$lic/WebView2/LICENSE.txt" '0AF8F1B807512AAE39C2AC1AA4D0CAE65CABECB6FD554B8439A5162A0D6ECA55'
Test-PinnedInput "$lic/WebView2/NOTICE.txt" '106423785C5B7EBA0A8E61D1837F2132E9C828E20AD530F565D981C1DF60DD90'
Test-PinnedInput "$app/WebView2Loader.dll" (Get-FileHash -LiteralPath "$release/WebView2Loader.dll").Hash
Copy-Item -LiteralPath $MinGWLicense -Destination "$lic/Rust/COPYING.MinGW-w64-runtime.txt"
Copy-Item -LiteralPath "$RustDoc/COPYRIGHT-library.html","$RustDoc/licenses" -Destination "$lic/Rust/std" -Recurse
$tab=[char]9
$index=@('name','version','license','source') -join $tab
$lines=foreach($p in ($packages|Where-Object source|Sort-Object name,version)){
    $dir="$lic/Rust/$($p.name)-$($p.version)"
    [void][IO.Directory]::CreateDirectory($dir)
    $texts=Get-ChildItem -LiteralPath (Split-Path -Parent $p.manifest_path) -File |
        Where-Object Name -Match '^(LICENSE|COPYING|NOTICE|UNLICENSE|LICENCE|AUTHORS|COPYRIGHT)'
    if ($texts) {
        foreach($f in $texts){Copy-Item -LiteralPath $f.FullName -Destination $dir}
    } elseif ($p.name -in 'webview2-com','webview2-com-macros','webview2-com-sys'){
        Copy-Item -LiteralPath "$PSScriptRoot/LICENSE-webview2-rs.txt" -Destination "$dir/LICENSE"
    } else { throw "Check missing license for $($p.name)" }
    @($p.name,$p.version,$p.license,"https://crates.io/crates/$($p.name)/$($p.version)") -join $tab
}
@($index)+$lines | Set-Content -LiteralPath "$lic/Rust/INDEX.tsv" -Encoding utf8NoBOM
$checks=foreach($file in (Get-ChildItem -LiteralPath $app -File -Recurse | Sort-Object FullName)){
    $short=[IO.Path]::GetRelativePath($app,$file.FullName).Replace('\','/')
    (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()+'  '+$short
}
$checks | Set-Content -LiteralPath "$app/SHA256SUMS.txt" -Encoding utf8NoBOM
[IO.Compression.ZipFile]::CreateFromDirectory($app,"$Out/$label-win64.zip",[IO.Compression.CompressionLevel]::Optimal,$true)
if ($ArchiveSource) {
    # Keep test inputs in the source kit. Only the three starter projects ship with the app.
    $inputs=@('.gitattributes','.gitignore','.github/workflows/ci.yml','Cargo.toml','Cargo.lock','build.rs',
        'LICENSE','README.md','README.en.md','THIRD_PARTY.md','快速入门.md',
        'AGENTS.md','clients/AGENTS.md','sample/AGENTS.md','tests/AGENTS.md','tools/AGENTS.md',
        'CONTRIBUTING.md','CODE_OF_CONDUCT.md','SECURITY.md','crates/frameweft-core','src','ui',
        'art/Frameweft.ico','art/mark.png','art/headland.png','art/journey.png',
        'docs/*.md','docs/images/boat.png','docs/images/locomotive.webp','docs/images/locomotive-45.png',
        'clients/python/frameweft.py','clients/typescript/frameweft.ts',
        'examples/*.rs','examples/meridian.py','examples/studio/*.py','examples/studio/*.ts',
        'examples/studio/headlines-task.json','examples/studio/mixed-task.json','examples/studio/pier-task.json',
        'tools/*.ps1','tools/*.py','tools/open','tools/runtime.sha256','tools/LICENSE-webview2-rs.txt',
        'tools/av-layout.c','tools/av-layout.txt','tests/README.md','tests/*.rs','tests/*.py',
        'tests/*.cjs','tests/*.ps1','tests/field_prints.json','tests/restoration_quality.json',
        'sample/向海而行.fw','sample/灯塔归港.fw','sample/潮声.wav',
        'sample/岬角·原片.mp4','sample/海边车站.mp4','sample/日落港湾.mp4',
        'sample/jobs.json','sample/station.srt','sample/字幕.srt','sample/versions.csv',
        'sample/分层与模板/多镜头 原片.mp4','sample/分层与模板/提取前.fw','sample/分层与模板/提取后.fw',
        'sample/分层与模板/平移 原片.mp4','sample/分层与模板/平移前.fw','sample/分层与模板/平移后.fw',
        'sample/分层与模板/数据表.csv','sample/分层与模板/箭头点.json',
        'sample/逐浪/潮汐.mp4','sample/逐浪/游鱼·原片.mp4','sample/逐浪/逐浪.fw','sample/逐浪/选点.json',
        'sample/逐浪/审阅起点.fw','sample/逐浪/寻潮.fwp','sample/逐浪/寻潮修改.json',
        'sample/潮汐图志/多语言.csv','sample/潮汐图志/海图·原片.mp4',
        'sample/潮汐图志/潮汐图志.fw','sample/潮汐图志/运动改字任务.json')
    $inputs+=$exampleFiles
    $sourceZip="$Out/$label-src.zip"
    git -C $root archive --format=zip "--prefix=$label/" -o $sourceZip $revision -- @inputs
    if ($LASTEXITCODE) { throw 'Source archive failed' }
    if ($openBuild) {
        Add-OpenSources $sourceZip "$label/" $root $SourceCache $OpenWork $CargoHome $packages $lic "$work/source-kit/sources/cargo"
    }
}
Write-Output "Frameweft $version $revision"
