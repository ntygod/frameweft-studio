# Run only the local desktop executable in a fresh, private WebView2 profile.
param([string]$App='.ai-work/deep/windows-open/target/release',
      [ValidateSet('scene','headlines','replaced','agent','moving','camera','recut','repeat','caption','pier','footage')][string]$Sample='scene',
      [string]$Case='direct',[string]$Tag='check')
$ErrorActionPreference='Stop'
# A project stores each medium relative to its own folder or as an absolute
# path. Name the missing file before the desktop starts.
function Resolve-Asset([string]$Path,[string]$Folder,[string]$Name,[string]$Project){
    $file=[IO.Path]::GetFullPath([IO.Path]::Combine($Folder,$Path))
    if(!(Test-Path -LiteralPath $file -PathType Leaf)){
        throw "「$Name」不存在：$file（$Project 中记录为 $Path）。请重新运行 tests/recut_caption.py 或修正素材路径"
    }
    $file
}
$root=(Resolve-Path -LiteralPath $App).Path
$dir=if($env:FRAMEWEFT_STUDIO_WORK){[IO.Path]::GetFullPath($env:FRAMEWEFT_STUDIO_WORK)}else{"$PWD\.ai-work\studio-tests"}
$data="$dir\profile-$([Guid]::NewGuid().ToString('N'))"
$port=Get-Random -Minimum 40500 -Maximum 49500
$environment=@{
    FRAMEWEFT_DATA=$data
    WEBVIEW2_USER_DATA_FOLDER="$data\web"
    FRAMEWEFT_FFMPEG_DIR="$root\bin"
    FRAMEWEFT_AGENT_LIVE=$null
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=$port --remote-debugging-address=127.0.0.1 --disable-background-timer-throttling --disable-renderer-backgrounding"
}
New-Item -ItemType Directory -Path $data -Force | Out-Null
# The moving sample is generated locally by tests/direct_text.py.
$project=if ($Sample -eq 'moving') {
    if(Test-Path "$dir\moving\source.fw"){"$dir\moving\source.fw"}else{'.ai-work/direct-text/source.fw'}
} elseif($Sample -eq 'repeat'){
    "$dir\repeat.fw"
} elseif ($Sample -in 'camera','recut') {
    "$dir\joint\$Sample.fw"
} elseif ($Sample -eq 'footage' -and $Case -eq 'receiveFilm') {
    $inputFile=(Resolve-Path -LiteralPath $env:FRAMEWEFT_UI_FOOTAGE).Path
    $kit=Split-Path -Parent $inputFile
    foreach($file in 'project.fw','collection.json','movie.mp4','media'){
        if(!(Test-Path -LiteralPath (Join-Path $kit $file))){throw "Incomplete local delivery, missing $file"}
    }
    Copy-Item -LiteralPath $kit -Destination "$data/recipient" -Recurse
    $folder=New-Item -ItemType Directory -Path "$data/再编辑"
    "$data/recipient/project.fw"
} elseif ($Sample -eq 'footage') {
    # Optional real projects, always run and save on a copy.
    $source=$env:FRAMEWEFT_UI_FOOTAGE
    if(!$source){throw '请将 FRAMEWEFT_UI_FOOTAGE 指向含媒体的 .fw 练习工程'}
    $source=(Resolve-Path -LiteralPath $source).Path
    $folder=Join-Path $data 'footage'
    New-Item -ItemType Directory -Path $folder | Out-Null
    $original=Get-Content -LiteralPath $source -Raw -Encoding utf8 | ConvertFrom-Json
    foreach($a in $original.assets){
        if([IO.Path]::GetFileName($a.path) -ne $a.path){throw '练习工程的媒体应在同一目录'}
        Copy-Item -LiteralPath (Resolve-Asset $a.path (Split-Path -Parent $source) $a.name $source) -Destination $folder
    }
    if($Case -eq 'projectShelf'){
        # Open actual project copies through the desktop. Never synthesize the
        # history list, the poster frames or the time the user opened a file.
        $shelf=Join-Path $data 'shelf'
        New-Item -ItemType Directory -Path $shelf | Out-Null
        foreach($item in (Get-ChildItem -LiteralPath (Split-Path -Parent $source) -File -Filter '*.fw')){
            $film=Get-Content -LiteralPath $item.FullName -Raw -Encoding utf8 | ConvertFrom-Json
            foreach($asset in $film.assets){
                if([IO.Path]::GetFileName($asset.path) -ne $asset.path){throw 'Shelf expects projects with sibling media'}
                $file=Resolve-Asset $asset.path $item.DirectoryName $asset.name $item.FullName
                Copy-Item -LiteralPath $file -Destination $shelf
            }
            Copy-Item -LiteralPath $item.FullName -Destination $shelf
        }
        Copy-Item -LiteralPath $source -Destination "$folder/edit.fw"
        "$folder/edit.fw"
    }elseif($Case -eq 'titleScope'){
        $title=$original.clips | Where-Object kind -EQ 'text' | Select-Object -First 1
        if(!$title){throw 'Expected a real title project with 96 frames'}
        $title.start=32
        $title.len=32
        $original | ConvertTo-Json -Depth 100 -Compress | Set-Content -LiteralPath "$folder/edit.fw" -Encoding utf8
        "$folder/edit.fw"
    }elseif($Case -in 'boatRaw','boatTrial'){
        $movie=($original.assets | Where-Object kind -EQ 'video' | Select-Object -First 1).path
        Join-Path $folder $movie
    }elseif($Case -eq 'glyphYear'){
        # Old projects predate observed digits. Recreate the text layer from
        # this very movie, retaining the intended frame and declared region.
        $line=$original.clips | Where-Object kind -EQ 'patch' | Select-Object -First 1
        $original.clips=@($original.clips | Where-Object kind -EQ 'video')
        $original | ConvertTo-Json -Depth 100 -Compress | Set-Content -LiteralPath "$folder/raw.fw" -Encoding utf8
        # The rectangle supplied by an operator before the engine expands it.
        $region=@(0.32477119565,0.75979721546,0.35165080428,0.14257705212)
        @{op='patch';id=$original.clips[0].id;t=66;rect=$region;original=$line.original;text=$line.original;
          start=$line.start;end=$line.start+$line.len;fitStyle=$true;keepOriginal=$true} |
            ConvertTo-Json -Depth 10 -Compress | & "$root\fw.exe" edit "$folder/raw.fw" - "$folder/edit.fw" | Out-Null
        if($LASTEXITCODE){throw 'Cannot measure source numerals'}
        "$folder/edit.fw"
    }elseif($Case -in 'boatDecor','boatLayout'){
        $plane=$original.clips | Where-Object plane | Select-Object -First 1
        $ornaments=foreach($x in .09,.91){
            @{key="leaf-$x";x=$x;y=.5;width=.06;content=@{kind='stroke';color='#fce8b4';diameter=1.3;points=@(@(0,4),@(5,0),@(10,4),@(5,8),@(0,4))}}
        }
        if($Case -eq 'boatLayout'){
            # Two genuine, independently editable strokes on a project copy.
            # No part of the effect is painted over a capture or baked into video.
            $ornaments=foreach($side in -1,1){
                $wave=for($i=0;$i -le 100;$i++){
                    $v=if($i -lt 10 -or $i -gt 58){0}else{[Math]::Sin(($i-10)*[Math]::PI/12)*-2.2}
                    ,@(($side*$i),$v)
                }
                @{key="wave-$side";x=(.5-$side*.353);y=.5;width=.24;content=@{kind='stroke';color='#153b38';diameter=1.9;points=$wave}}
            }
        }
        Copy-Item -LiteralPath $source -Destination "$folder/plain.fw"
        @{op='surfaceArt';id=$plane.id;t=24;artwork=$ornaments} |
            ConvertTo-Json -Depth 10 -Compress | & "$root\fw.exe" edit "$folder/plain.fw" - "$folder/edit.fw" | Out-Null
        if($LASTEXITCODE){throw 'Cannot create the decorated sign'}
        "$folder/edit.fw"
    }else{
        Copy-Item -LiteralPath $source -Destination "$folder/edit.fw"
        "$folder/edit.fw"
    }
} elseif ($Sample -eq 'pier') {
    # The desktop may save this copy. Keep the repo and all previous runs untouched.
    $folder=Join-Path $data 'pier'
    New-Item -ItemType Directory -Path $folder | Out-Null
    if($Case -in 'scopeReopenUnchanged','scopeReopenFirst','scopeReopenSecond'){
        $name=$Case.Substring('scopeReopen'.Length).ToLowerInvariant()
        $base=Join-Path $env:FRAMEWEFT_SCOPE_COPIES $name
        Copy-Item -LiteralPath "$base/$name.fw" -Destination "$folder/pier.fw"
        Copy-Item -LiteralPath "$base/pier.mp4","$base/sails.png" -Destination $folder
    } else {
        Copy-Item -LiteralPath 'sample/流光/pier.fw','sample/流光/pier.mp4','sample/流光/sails.png' -Destination $folder
    }
    if($Case -in 'scopeGap','scopeArtGap','outputRisk','scopeChoices','scopePlain'){
        $copy=Join-Path $folder 'pier.fw'
        $doc=Get-Content -LiteralPath $copy -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
        if($Case -in 'scopeGap','scopeArtGap','outputRisk'){
            $plane=($doc.clips | Where-Object param -EQ 'second').plane
            $plane.frames=@($plane.frames | Where-Object f -NE 15)
        } elseif($Case -eq 'scopeChoices'){
            $layer=($doc.clips | Where-Object param -EQ 'first').Clone()
            $layer.id+='b'
            $layer.param='other'
            $layer.track=$doc.tracks
            $doc.tracks++
            $doc.clips+=@($layer)
        } else {
            $doc.clips=@($doc.clips | Where-Object kind -EQ 'video')
        }
        $doc | ConvertTo-Json -Compress -Depth 100 | Set-Content -LiteralPath $copy -Encoding utf8NoBOM
    }
    if($Case -eq 'scopeReadOnly'){(Get-Item -LiteralPath "$folder\pier.fw").IsReadOnly=$true}
    Join-Path $folder 'pier.fw'
} elseif ($Sample -eq 'caption') {
    # Written by tests/recut_caption.py. Work on private copies with absolute media paths.
    $session=if($env:FRAMEWEFT_CAPTION_SESSION){$env:FRAMEWEFT_CAPTION_SESSION}else{"$dir\caption"}
    $list=Join-Path $session 'session.json'
    if(!(Test-Path -LiteralPath $list -PathType Leaf)){throw "缺少 $list。请先运行 tests/recut_caption.py，或设置 FRAMEWEFT_CAPTION_SESSION"}
    $pair=Get-Content -LiteralPath $list -Encoding utf8 -Raw | ConvertFrom-Json
    # -Media also copies every medium into the profile, so the check may change it.
    function Copy-Private($from,$to,[switch]$Media){
        if(!(Test-Path -LiteralPath $from -PathType Leaf)){throw "缺少工程 $from。请先运行 tests/recut_caption.py"}
        $folder=Split-Path -Parent (Resolve-Path -LiteralPath $from).Path
        $doc=Get-Content -LiteralPath $from -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
        foreach($a in $doc.assets){
            $file=Resolve-Asset $a.path $folder $a.name $from
            if($Media){
                $copy=Join-Path (Split-Path -Parent $to) "media\$($a.id)-$(Split-Path -Leaf $file)"
                New-Item -ItemType Directory -Path (Split-Path -Parent $copy) -Force | Out-Null
                Copy-Item -LiteralPath $file -Destination $copy
                $file=$copy
            }
            $a.path=$file
        }
        $doc | ConvertTo-Json -Compress -Depth 100 | Set-Content -LiteralPath $to -Encoding utf8
        $to
    }
    if($Case -in 'collectCopy','collectFont'){
        $copied=Copy-Private $pair.previous (Join-Path $data 'source.fw') -Media
        if($Case -eq 'collectFont'){
            # Simulate a missing typeface on the second person's machine
            # without changing any machine fonts or the source project.
            $doc=Get-Content -LiteralPath $copied -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
            $sign=$doc.clips | Where-Object param -EQ 'second'
            $sign.plane.artwork[0].content.font='Frameweft Missing Caption'
            $doc | ConvertTo-Json -Compress -Depth 100 | Set-Content -LiteralPath $copied -Encoding utf8
        }
        $copied
    }
    elseif($Case -eq 'recutTwin'){
        $twin=Get-ChildItem -LiteralPath "$session\twin" -Filter 'kept-*.fw' | Where-Object {
            $candidate=Get-Content -LiteralPath $_.FullName -Raw -Encoding utf8 | ConvertFrom-Json
            @($candidate.clips | Where-Object plane).Count -eq 2
        } | Select-Object -First 1
        Copy-Private $twin.FullName (Join-Path $data 'new.fw')
    }
    elseif($Case -eq 'captionEdit'){ Copy-Private "$session\ui-adopted.fw" (Join-Path $data 'adopted.fw') }
    else { Copy-Private $pair.project (Join-Path $data 'new.fw') -Media:($Case -eq 'captionDisk') }
} else { "sample/海岸手记/$Sample.fw" }
$extra=''
if($Case -eq 'flash'){$project="$dir\temporal\calibrated.fw"}
if($Case -eq 'missingPair'){
    $copy=Join-Path $data 'copy'
    New-Item -ItemType Directory -Path $copy | Out-Null
    Copy-Item -LiteralPath $project,'sample/海岸手记/mark.png' -Destination $copy
    $project=Join-Path $copy 'headlines.fw'
}
if($Case -in 'handoff','missingPair'){
    $pair=(Get-Content -LiteralPath "$dir\exchange-path.txt" -Raw -Encoding utf8).Trim()
    $goals=(Resolve-Path -LiteralPath 'examples/studio/headlines-task.json').Path
    $extra=' --task "'+$goals+'" --proposal "'+$pair+'\candidate.fwp" --return "'+$pair+'\checked.fwp"'
}
if($Case -in 'caption','captionFront','captionKept','captionDisk','graphicImage','graphicStroke','recutTwin'){
    # captionFront starts from the draft whose caption overlaps the title,
    # captionKept from one that keeps the original word under its caption.
    $source=switch($Case){ 'captionFront' {$pair.raw} 'captionKept' {$pair.keptWord} default {$pair.previous} }
    if($Case -in 'graphicImage','graphicStroke'){
        $layer=if($Case -eq 'graphicImage'){
            $inputs=Get-Content -LiteralPath $source -Raw -Encoding utf8 | ConvertFrom-Json
            $image=$inputs.assets | Where-Object kind -EQ 'image' | Select-Object -First 1
            @{key='sail';x=.5;y=.835;width=.075;content=@{kind='image';asset=$image.id}}
        }else{
            @{key='underline';x=.5;y=.835;width=.17;content=@{kind='stroke';color='#635642';diameter=1.8;points=@(@(0,1),@(6,0),@(15,1.7))}}
        }
        $design=Join-Path $data 'one-item.fw'
        @{op='surfaceArt';id=$pair.row;t=48;artwork=@($layer)} | ConvertTo-Json -Depth 10 -Compress |
            & "$root\fw.exe" edit $source - $design | Out-Null
        if($LASTEXITCODE){throw 'Unable to generate the single-item old design'}
        $source=$design
    }
    $old=Copy-Private $source (Join-Path $data 'old.fw')
    $extra=' --from-cut "'+$old+'"'
}
if($Case -eq 'recut'){
    $pair=Get-Content -LiteralPath "$dir\joint\session.json" -Encoding utf8 -Raw | ConvertFrom-Json
    # Deliberately change this private copy between preview and adoption.
    $doc=Get-Content -LiteralPath $pair.project -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    $take=$doc.assets | Where-Object { $_.id -eq 'new-audio' }
    $audio=Join-Path $data 'take.wav'
    Copy-Item -LiteralPath $take.path -Destination $audio
    $take.path=$audio
    $project=Join-Path $data 'new.fw'
    $doc | ConvertTo-Json -Compress -Depth 100 | Set-Content -LiteralPath $project -Encoding utf8
    $old=(Resolve-Path -LiteralPath $pair.previous).Path
    $extra=' --from-cut "'+$old+'"'
}
$samplePath=(Resolve-Path -LiteralPath $project).Path
$launch=@{}
if($Case -in 'projects','recovery','projectShelf','receiveFilm'){
    if($Case -eq 'recovery'){
        # An interrupted, private session. The same relative files must still resolve.
        Copy-Item -LiteralPath "$folder/pier.mp4","$folder/sails.png" -Destination $data
        Copy-Item -LiteralPath $samplePath -Destination "$data/recovery.autosave"
    }
}else{
    $launch.ArgumentList='"'+$samplePath+'"'+$extra
}
$picker=$null
if($Case -eq 'batchCancel'){$environment.FRAMEWEFT_SERIAL_BATCH='1'}
if($Case -in 'batchDelivery','batchCancel','collectCopy','collectFont'){
    New-Item -ItemType Directory -Path "$data\delivery" | Out-Null
}
$appProcess=Start-Process -WindowStyle Hidden -Environment $environment -FilePath "$root\Frameweft.exe" @launch -PassThru
try {
    for ($i=0;$i -lt 160;$i++) {
        if ($appProcess.HasExited) {throw "Desktop exited ($($appProcess.ExitCode))"}
        try {
            if ((Invoke-RestMethod -NoProxy -Uri "http://127.0.0.1:$port/json/list" -TimeoutSec 2).url -like 'http://frame.localhost*') {break}
        } catch {}
        Start-Sleep -Milliseconds 60
    }
    if($env:FRAMEWEFT_UI_NATIVE -eq '1'){
        if($env:FRAMEWEFT_UI_DPR){throw 'Select a Windows client size or a WebView scale override, not both'}
        if($env:FRAMEWEFT_UI_VIEWPORT -notmatch '^([0-9]{3,4})x([0-9]{3,4})$'){throw 'Specify a Windows client size'}
        $width,$height=[int]$Matches[1],[int]$Matches[2]
        if($width -lt 940 -or $height -lt 620){throw 'Below the Studio minimum'}
        # Exercise Windows sizing on this test process only. Keep display
        # settings and the user's own Studio windows unchanged.
        if(!('StudioClientRect' -as [type])){
            Add-Type -TypeDefinition @"
            using System;
            using System.Runtime.InteropServices;
            public static class StudioClientRect {
                [StructLayout(LayoutKind.Sequential)]
                struct Rect { public int left,top,right,bottom; }
                [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
                [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
                [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
                [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h,int cmd);
                [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,out Rect r);
                [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
                [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int ht,uint flags);
                [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
                public static int[] Resize(IntPtr h,int expected,int width,int height) {
                    GetWindowThreadProcessId(h,out uint owner);
                    if (h==IntPtr.Zero || owner!=expected) throw new Exception("Unexpected Studio window owner");
                    var previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
                    try {
                        if (IsZoomed(h)) ShowWindow(h,4); // SW_SHOWNOACTIVATE
                        if (!GetClientRect(h,out var client) || !GetWindowRect(h,out var win)) throw new Exception("Client area unavailable");
                        var dpi=(int)GetDpiForWindow(h);
                        var w=(int)Math.Round(width*dpi/96.0);
                        var ht=(int)Math.Round(height*dpi/96.0);
                        var dw=win.right-win.left-client.right;
                        var dh=win.bottom-win.top-client.bottom;
                        if (!SetWindowPos(h,IntPtr.Zero,0,0,w+dw,ht+dh,0x16)) throw new Exception("Cannot resize Studio");
                        if (!GetClientRect(h,out client)) throw new Exception("Cannot read back the client size");
                        return new[]{client.right,client.bottom,dpi,w,ht};
                    } finally { if(previous!=IntPtr.Zero)SetThreadDpiAwarenessContext(previous); }
                }
            }
"@
        }
        $appProcess.Refresh()
        if($appProcess.ProcessName -ne 'Frameweft'){throw 'Unexpected Studio process'}
        $rect=[StudioClientRect]::Resize($appProcess.MainWindowHandle,$appProcess.Id,$width,$height)
        Write-Output "Windows client $($rect[0])x$($rect[1]) px, $($rect[2]) dpi"
        if($rect[0] -ne $rect[3] -or $rect[1] -ne $rect[4]){throw 'Windows client size mismatch'}
    }
    if($Case -in 'output','outputFilm','outputTeaser','receiveFilm','outputConflict','boatRaw','boatTrial','batchDelivery','batchCancel','collectCopy','collectFont','scopeReadOnly'){
        # Only known dialogs of this Studio PID and paths in its private profile.
        $mode=if($Case -eq 'collectFont'){'collectCopy'}elseif($Case -eq 'boatTrial'){'boatRaw'}else{$Case}
        $picker=Start-Job -ArgumentList $appProcess.Id,$data,$mode -ScriptBlock {
            param([int]$AppId,[string]$ProfileDir,[string]$Scenario)
            $ErrorActionPreference='Stop'
            $batch='选择批量导出的文件夹'
            $verify='选择包含 collection.json 的交接文件夹'
            $sequence=switch($Scenario){
                'batchDelivery' {$batch;$batch;$batch}
                'batchCancel' {$batch;$batch}
                'collectCopy' {'选择保存位置，程序将在其中新建工程副本';$verify;$verify;'保存工程'}
                'boatRaw' {'保存工程'}
                'receiveFilm' {'保存工程'}
                'scopeReadOnly' {'保存工程'}
                default {'选择导出位置'}
            }
            $app=Get-Process -Id $AppId
            if($app.ProcessName -ne 'Frameweft'){throw 'Expected the running Studio test instance'}
            Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
            Add-Type -TypeDefinition @"
            using System;
            using System.Runtime.InteropServices;
            using System.Text;
            public static class TestPicker {
                [DllImport("user32.dll", CharSet=CharSet.Unicode)]
                static extern IntPtr SendMessage(IntPtr h, uint message, IntPtr len, string text);
                [DllImport("user32.dll", CharSet=CharSet.Unicode)]
                static extern IntPtr SendMessage(IntPtr h, uint message, IntPtr len, StringBuilder text);
                [DllImport("user32.dll")]
                static extern bool PostMessage(IntPtr h, uint message, IntPtr w, IntPtr l);
                [DllImport("user32.dll")]
                static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
                public static void Save(IntPtr edit, IntPtr save, int app, string path) {
                    GetWindowThreadProcessId(edit, out var e);
                    GetWindowThreadProcessId(save, out var b);
                    if (e!=app || b!=app) throw new Exception("Unexpected control owner");
                    SendMessage(edit,0x000C,IntPtr.Zero,path); // WM_SETTEXT
                    var read = new StringBuilder(path.Length+4);
                    SendMessage(edit,0x000D,(IntPtr)read.Capacity,read); // WM_GETTEXT
                    if (read.ToString()!=path) throw new Exception("Unexpected filename");
                    if(!PostMessage(save,0x00F5,IntPtr.Zero,IntPtr.Zero)) throw new Exception("Save button unavailable");
                }
            }
"@
            $element=[System.Windows.Automation.AutomationElement]
            $desc=[System.Windows.Automation.TreeScope]::Descendants
            function Find-PickerControl($root,$id){
                $root.FindFirst($desc,[System.Windows.Automation.PropertyCondition]::new($element::AutomationIdProperty,$id))
            }
            $owner=[System.Windows.Automation.PropertyCondition]::new($element::ProcessIdProperty,$AppId)
            foreach($title in $sequence){
                $path=switch($title){
                    '选择导出位置' {"$ProfileDir\first-24.mp4"}
                    '保存工程' {"$ProfileDir\footage\kept.fw"}
                    default {"$ProfileDir\delivery"}
                }
                if($Scenario -in 'outputFilm','outputTeaser'){
                    $dest=(New-Item -ItemType Directory -Path "$ProfileDir\导出\中文版").FullName
                    $path=Join-Path $dest $(if($Scenario -eq 'outputFilm'){'Meridian · 地名复核.mp4'}else{'Meridian_Teaser.mp4'})
                }
                if($Scenario -eq 'collectCopy' -and $title -eq '保存工程'){$path="$ProfileDir\recipient.fw"}
                if($Scenario -eq 'receiveFilm' -and $title -eq '保存工程'){$path="$ProfileDir\再编辑\二次修改.fw"}
                if($Scenario -eq 'scopeReadOnly'){$path="$ProfileDir\pier\another.fw"}
                if($title -in '选择导出位置','保存工程' -and (Test-Path -LiteralPath $path)){throw 'The test requires a new file'}
                $timer=[Diagnostics.Stopwatch]::StartNew()
                $matched=$false
                while($timer.Elapsed.TotalSeconds -lt 120 -and !$app.HasExited){
                    foreach($win in $element::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children,$owner)){
                        if($win.Current.Name -ne $title -or $win.Current.ClassName -ne '#32770'){continue}
                        if($title -eq $verify){
                            $path=if($verifiedBroken){"$ProfileDir\recipient"}else{"$ProfileDir\incomplete"}
                            if(!(Test-Path -LiteralPath "$path\collection.json")){throw 'Expected the private collection'}
                        }
                        $box=Find-PickerControl $win 'FileNameControlHost'
                        if(!$box){$box=Find-PickerControl $win '1148'}
                        $edit=if($box){Find-PickerControl $box '1001'}else{Find-PickerControl $win '1152'}
                        $save=$win.FindAll($desc,[System.Windows.Automation.PropertyCondition]::new($element::AutomationIdProperty,'1')) | Where-Object {$_.Current.ClassName -eq 'Button'} | Select-Object -First 1
                        if(!$edit -or !$save -or !$save.Current.IsEnabled -or $edit.Current.ClassName -ne 'Edit'){continue}
                        [TestPicker]::Save($edit.Current.NativeWindowHandle,$save.Current.NativeWindowHandle,$app.Id,$path)
                        if($title -eq $verify){$verifiedBroken=$true}
                        Write-Output "$title $path"
                        $matched=$true
                        Start-Sleep -Milliseconds 400
                        break
                    }
                    if($matched){break}
                    Start-Sleep -Milliseconds 120
                }
                if(!$matched){break}
            }
        }
    }
    # captionDisk writes the private copies with this build's CLI, as another program would.
    node tests/studio_ui.cjs $port $Sample $Case $Tag $data "$root\fw.exe"
    if ($LASTEXITCODE) {throw "Desktop check failed ($Case)"}
} finally {
    if (!$appProcess.HasExited) {
        [void]$appProcess.CloseMainWindow()
        if (!$appProcess.WaitForExit(2000)) { $appProcess.Kill() }
    }
    if($picker){
        if(!(Wait-Job -Job $picker -Timeout 3)){Stop-Job -Job $picker}
        Receive-Job -Job $picker
    }
}
