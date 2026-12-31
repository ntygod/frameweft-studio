[CmdletBinding()]
param([Parameter(Mandatory)][string]$App,
 [string]$Cache=(Join-Path $PSScriptRoot '../.ai-work/deep/glyph/weights'),
 [switch]$Offline, [string]$Python)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $App).Path
$dst=Join-Path $root 'bin/vos/ocr'
$notice=Join-Path $root 'licenses/ocr'
if (!(Test-Path "$root/bin/vos/onnxruntime.dll")) {throw '请先用 tools/dev-vos.ps1 装配 DirectML 运行库'}
New-Item -ItemType Directory -Path $dst,$notice,$Cache -Force|Out-Null
foreach ($item in @(
 @('v6_small_det','28fe5895c24fd108c19eb3e8479f4ab385fbfc62','D73E0058B7A8086BBD57F3D10B8BCD4FF95363F67E06E2762B5E814FE9C9410E'),
 @('v6_medium_rec','50c7eacafc52fa7bcf4194e8cd08e46f8558504b','9C09ABF0957F7968C7586464B7397B84AD2387A0497A351AF40E9ACC71B673BA')
)){
 $name,$rev,$hash=$item
 $base="https://huggingface.co/PaddlePaddle/PP-OCR${name}_onnx/resolve/$rev"
 foreach ($entry in @('inference.onnx','inference.yml','README.md','LICENSE')) {
   $url=if($entry -eq 'LICENSE'){'https://raw.githubusercontent.com/PaddlePaddle/PaddleOCR/main/LICENSE'}else{"$base/$entry"}
   $file=$name+$entry.Replace('inference','')
   $path=Join-Path $Cache $file
   if (!(Test-Path -LiteralPath $path)){
     if ($Offline){throw "Missing $path"}
     curl.exe -fsSL --retry 2 $url -o "$path.partial"
     if ($LASTEXITCODE){throw "Could not download $url"}
     Move-Item -LiteralPath "$path.partial" -Destination $path
   }
   if ($entry -eq 'inference.onnx' -and (Get-FileHash $path).Hash -ne $hash){throw "Incorrect graph $name"}
   if ($file -eq 'v6_medium_rec.yml' -and (Get-FileHash $path).Hash -ne '991B700FACF5B50A7DE193468207D5F4255B538DDE0D312AE3B7C7A9B6873129'){throw 'Incorrect CTC dictionary'}
   if ($entry.StartsWith('inference')) {Copy-Item -LiteralPath $path -Destination $dst}
   else { Copy-Item -LiteralPath $path -Destination $notice }
 }
}
$graphInfo='Original ONNX graphs and configurations, no modifications.'
if ($Python) {
   & $Python (Join-Path $PSScriptRoot 'compact_ctc.py') (Join-Path $dst 'v6_medium_rec.onnx')
   if ($LASTEXITCODE) {throw 'CTC graph conversion failed.'}
   $graphInfo='Recognition graph modified by Frameweft to append ArgMax and ReduceMax after softmax. Weights unchanged.'
}
@"
PP-OCRv6 by PaddlePaddle and contributors. Apache License 2.0.
$graphInfo See model cards and license here.
https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/tree/28fe5895c24fd108c19eb3e8479f4ab385fbfc62
https://huggingface.co/PaddlePaddle/PP-OCRv6_medium_rec_onnx/tree/50c7eacafc52fa7bcf4194e8cd08e46f8558504b
"@ |Set-Content -Encoding utf8 "$notice/NOTICE.txt"
