[CmdletBinding()]
param(
 [Parameter(Mandatory)][string]$App,
 [string]$Cache=(Join-Path $PSScriptRoot '../.ai-work/deep/lift/weights'),
 [string]$Python,
 [switch]$Offline
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath $App).Path
$dst=Join-Path $root 'bin/vos'
$notice=Join-Path $root 'licenses/lama'
if (!(Test-Path "$dst/onnxruntime.dll")){throw '先运行 tools/dev-vos.ps1 装配 DirectML'}
New-Item -ItemType Directory -Path $Cache,$notice -Force|Out-Null
$rev='7be723c92809c3b52f1bc11c1c403081b5243656'
$link="https://huggingface.co/g-ronimo/lama/resolve/$rev"
$onnx='lama_512_fp16.onnx'
foreach($file in @('LICENSE','README.md',$onnx)){
 $path=Join-Path $Cache $file
 if (!(Test-Path -LiteralPath $path)) {
    if ($Offline) {throw "Missing $path"}
    $src=if ($file -eq 'LICENSE'){'https://raw.githubusercontent.com/advimman/lama/main/LICENSE'}else{"$link/$file"}
    curl.exe -fsSL --retry 2 $src -o "$path.partial"
    if ($LASTEXITCODE) {throw "Could not download $file"}
    Move-Item -LiteralPath "$path.partial" -Destination $path
 }
 if ($file -eq $onnx){
    if ((Get-FileHash $path).Hash -ne '1fa042eaf30a6660b9190f0a1512d27bdceff90fab172af295303cdf2905e516'){throw 'Incorrect 512x512 LaMa FP16 graph'}
    if (!$Python) {throw '请指定已安装 ONNX 与 NumPy 的开发期 Python 路径'}
    & $Python "$PSScriptRoot/lama_graph.py" $path "$dst/lama_dml.onnx"
    if ($LASTEXITCODE) {throw 'Graph conversion failed'}
 } else {Copy-Item -LiteralPath $path -Destination $notice}
}
@"
LaMa. Samsung Research and contributors. Apache-2.0.
Original repository: https://github.com/advimman/lama
ONNX conversion by g-ronimo. Model card and license retained.
Source graph $link/$onnx
Modified by Frameweft via tools/lama_graph.py. Complex channels are grouped into separate real and imaginary blocks with permuted weights to avoid 5-D reshapes in DirectML.
Local optional background inpainting. No training data or external service.
"@ | Set-Content -Encoding utf8 -LiteralPath "$notice/NOTICE.txt"
