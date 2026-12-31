# Prepare an optional LOCAL inference component for a developer build.
# No runtime package manager or network calls. Run from the source tree.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$App,
    [string]$Cache = (Join-Path $PSScriptRoot '../.ai-work/deep/vos/weights'),
    [string]$Python,
    [switch]$StepOnly,
    [switch]$Offline
)
$ErrorActionPreference='Stop'
$App=(Resolve-Path -LiteralPath $App).Path
$bin=Join-Path $App 'bin/vos'
$licenses=Join-Path $App 'licenses/vos'
$revision='66673b5db39371b7dd7847f4d3bc0d4f4179b79e'
$repo="https://huggingface.co/diffusionstudio/sam2.1-tiny-video-onnx-fp16/resolve/$revision"
$ort='https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.22.0/microsoft.ml.onnxruntime.directml.1.22.0.nupkg'
$files=@{
    'constants.json'='67583810f4b80b762285377a5cc1066bbe19cdf8ef7fc87ff6aa78fc79830ef2'
    'mask_decoder.onnx'='6bc158b0d028777ca2e25203ece0f27429c436de39a5c7fe301b3858d6059789'
    'memory_attention.onnx'='67c4e4da01bc7f501b88294bb19a8200362915ece04e9d7e367a437658f342c9'
    'memory_encoder.onnx'='8b2bb6810444cee684ef938b7464c5645653f236014f5497c3db3654818cc7ce'
    'ort-dml.zip'='29f9872d786236b79aa83f94482f3a17c14297e4833768d6d0ed4883ee732e60'
    'pointer_tpos.onnx'='3ab5bfce40ed01208301b2d8f596b9c9f7f493dcd7e09ef01ec22e5be3694bd7'
    'vision_encoder.onnx'='24e9ccf5994be5c8dd93ebe771a4cc4f8bb122d0524555ac3ba4e7141710b133'
}
New-Item -ItemType Directory -Force -Path $Cache,$bin,$licenses | Out-Null
function Get-VosArtifact([string]$Name,[string]$Url,[string]$Hash) {
    $file=Join-Path $Cache $Name
    if (!(Test-Path -LiteralPath $file)) {
        if ($Offline) {throw "Missing $file"}
        curl.exe -fsSL --retry 2 $Url -o "$file.partial"
        if ($LASTEXITCODE) {throw "Could not download $Name"}
        if ($Hash -and (Get-FileHash -LiteralPath "$file.partial").Hash -ne $Hash) {throw "SHA256 mismatch $Name"}
        Move-Item -LiteralPath "$file.partial" -Destination $file
    }
    if ($Hash -and (Get-FileHash -LiteralPath $file).Hash -ne $Hash) {throw "SHA256 mismatch $Name"}
}
Get-VosArtifact 'README.md' "$repo/README.md"
Get-VosArtifact 'SAM2-LICENSE' 'https://raw.githubusercontent.com/facebookresearch/sam2/main/LICENSE'
foreach($name in $files.Keys) {
    $url=if($name -eq 'ort-dml.zip'){$ort}elseif($name.EndsWith('.onnx')){"$repo/onnx/$name"}else{"$repo/$name"}
    Get-VosArtifact $name $url $files[$name]
    if ($name -ne 'ort-dml.zip') {Copy-Item -LiteralPath (Join-Path $Cache $name) -Destination $bin}
}
Copy-Item -LiteralPath "$Cache/README.md","$Cache/SAM2-LICENSE" -Destination $licenses
tar.exe -xf "$Cache/ort-dml.zip" -C $licenses LICENSE ThirdPartyNotices.txt
if ($LASTEXITCODE) {throw 'ORT license files'}
tar.exe -xf "$Cache/ort-dml.zip" -C $bin --strip-components 3 runtimes/win-x64/native/onnxruntime.dll runtimes/win-x64/native/onnxruntime_providers_shared.dll
if ($LASTEXITCODE) {throw 'ORT binaries'}
if ($Python) {
    $flag=if ($StepOnly){@('--step-only')}else{@()}
    & $Python "$PSScriptRoot/vos_graphs.py" $bin @flag
    if ($LASTEXITCODE) {throw 'ONNX compilation failed'}
}
@"
SAM 2.1 Hiera Tiny, Meta Platforms, Inc. and affiliates, Apache-2.0
ONNX export by Diffusion Studio at $repo
Original graphs retained. Frameweft's optional step.onnx merges three graphs
with fixed no-prompt inputs. Optional cpu/ graphs promote FP16 to FP32.
See tools/vos_graphs.py in the corresponding Frameweft sources.
Microsoft.ML.OnnxRuntime.DirectML 1.22.0, MIT. Source:
https://github.com/microsoft/onnxruntime/tree/v1.22.0
DirectML.dll is supplied by the operating system and is not included.
"@ | Set-Content -Encoding utf8 -LiteralPath "$licenses/NOTICE.txt"
Write-Output "Prepared $bin"
