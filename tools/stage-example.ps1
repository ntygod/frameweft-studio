# Copy only the files which make up the shipped examples. Return the same
# relative names to git archive. Local exports must stay out of both ZIPs.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference='Stop'
$examples=[ordered]@{
    '海岸手记'=@('coast.mp4','mark.png','scene.fw','agent.fw','plan.json','replaced.fw',
        'type.json','headlines.fw','mixed.fw','glass.png','review.json','review.fwp','recut.fw','recut.mp4')
    '流光'=@('prism.mp4','scene.fw','move.json','moved.fw','sail.json','sail.fw','pier.mp4','sails.png','pier.fw')
    '机车号'=@('train.mp4','31042.fw','31842.fw','31852.fw')
}
foreach($example in $examples.Keys) {
    [void][IO.Directory]::CreateDirectory("$Destination/sample/$example")
    foreach($name in @('README.md') + $examples[$example]) {
        $file="sample/$example/$name"
        Copy-Item -LiteralPath "$PSScriptRoot/../$file" -Destination "$Destination/$file" -Force
        $file
    }
}
