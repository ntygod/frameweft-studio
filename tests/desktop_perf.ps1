param([string]$App,[string]$Tag,[string]$Project='mix',[string]$Mode='default',[double]$Seconds=5)
$ErrorActionPreference='Stop'
$d=if($env:FRAMEWEFT_PERF_ROOT){$env:FRAMEWEFT_PERF_ROOT}else{"$PWD\.ai-work\deep"}
$lib=(Resolve-Path -LiteralPath $App).Path
$env:FRAMEWEFT_DATA="$d\ui-$Tag"
if($Mode -eq 'read7'){$env:FRAMEWEFT_DATA="$d\read7\ui-$Tag"}
if($Mode -eq 'sequence7'){$env:FRAMEWEFT_DATA="$d\sequence7\ui-$Tag"}
if($Mode -eq 'agent'){$env:FRAMEWEFT_DATA="$d\agent\ui-$Tag"}
if($Mode -eq 'proxy'){$env:FRAMEWEFT_DATA="$d\proxy-ui"}
$env:WEBVIEW2_USER_DATA_FOLDER="$env:FRAMEWEFT_DATA\web"
$port=Get-Random -Minimum 32005 -Maximum 40300
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=$port --remote-debugging-address=127.0.0.1 --disable-background-timer-throttling --disable-renderer-backgrounding"
$start=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$folder=if($Mode -in 'plane','vos','glyph','matrix','agent','sequence7','read7'){$Mode}elseif($Mode -eq 'lift'){'vos'}else{'media'}
$process=Start-Process -WindowStyle Hidden -FilePath "$lib\Frameweft.exe" -ArgumentList ('"'+$d+'\'+$folder+'\'+$Project+'.fw"') -PassThru
$watch=$null
if($env:FRAMEWEFT_METRICS -eq '1'){
  # Only sample descendants of the private test window. Short-lived tasks
  # can escape this interval, so CPU seconds are a lower bound.
  $watch=Start-ThreadJob -ArgumentList $process.Id,"$d\$Tag-usage.csv" -ScriptBlock {
    param($rootId,$report)
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $stats=[Collections.Generic.List[object]]::new()
    $cpu=@{}
    while($null -ne ($rootProc=Get-Process -Id $rootId -ErrorAction SilentlyContinue)){
      $owned=@{$rootId=$rootProc}
      $candidates=@(Get-Process -Name msedgewebview2,ffmpeg,ffprobe -ErrorAction SilentlyContinue)
      do {
         $n=$owned.Count
         foreach($proc in $candidates){
            if($null -ne $proc.Parent -and $null -ne $proc.Parent.Id -and $owned.ContainsKey($proc.Parent.Id)){ $owned[$proc.Id]=$proc }
         }
      }while($owned.Count -gt $n)
      $rss=0
      foreach($p in $owned.Values){$rss+=$p.WorkingSet64; if($null -ne $p.CPU){$cpu[$p.Id]=$p.CPU}}
      $atMs=$timer.ElapsedMilliseconds
      $appCPU=$rootProc.CPU
      $appMB=[math]::Round($rootProc.WorkingSet64/1MB)
      $video=$null
      if($env:FRAMEWEFT_GPU_METRICS -eq '1'){
        # Query only this process tree. A missing GPU counter is not zero usage.
        $paths=@($owned.Keys | ForEach-Object { "\GPU Process Memory(pid_${_}_*)\Dedicated Usage" })
        $values=try{(Get-Counter -Counter $paths -ErrorAction SilentlyContinue).CounterSamples | Where-Object {$_.Status -in 0,1}}catch{$null}
        if($values){$video=[math]::Round(($values.CookedValue|Measure-Object -Sum).Sum/1MB)}
      }
      $stats.Add([pscustomobject]@{dedicatedMB=$video;ms=$atMs;appMB=$appMB;sumMB=[math]::Round($rss/1MB);count=$owned.Count;appCPU=$appCPU;cpu=($cpu.Values|Measure-Object -Sum).Sum})
      Start-Sleep -Milliseconds 480
    }
    $stats|Export-CSV -LiteralPath $report
  }
}
try{
  for($i=0;$i -lt 150;$i++){
    try{ if((Invoke-RestMethod -NoProxy -Uri "http://127.0.0.1:$port/json/list" -TimeoutSec 2).url -like 'http://frame.localhost*'){break} } catch {}
    Start-Sleep -Milliseconds 40
  }
  if($Mode -eq 'plane'){node 'tests/plane_ui.cjs' $port $Tag}
  elseif($Mode -eq 'read7'){node 'tests/read_ui.cjs' $port $Tag}
  elseif($Mode -eq 'sequence7'){node 'tests/scene_ui.cjs' $port $Tag}
  elseif($Mode -eq 'agent'){node 'tests/agent_ui.cjs' $port $Tag}
  elseif($Mode -eq 'matrix'){node 'tests/template_ui.cjs' $port $Tag}
  elseif($Mode -eq 'glyph'){node 'tests/glyph_ui.cjs' $port $Tag}
  elseif($Mode -eq 'lift'){node 'tests/lift_ui.cjs' $port $Tag}
  elseif($Mode -eq 'vos'){node 'tests/vos_ui.cjs' $port $Tag}
  else{node 'tests/desktop_perf.cjs' $port $Tag $start $Mode $Seconds}
  if($LASTEXITCODE){throw "Failed $Tag"}
}finally{
  if(!$process.WaitForExit(1800)){[void]$process.CloseMainWindow()}
  if($watch){$watch|Wait-Job -Timeout 4|Receive-Job; $watch|Remove-Job -Force}
}
