# Requires PowerShell 7. Source archives stay in the cache in their original form.
function Read-MediaInputs([string]$Cache,[switch]$Fetch,[switch]$SourceOnly) {
    $records=Get-Content -LiteralPath "$PSScriptRoot/sources.json" -Raw | ConvertFrom-Json
    foreach($entry in $records) {
        if($SourceOnly -and $entry.extractTool){continue}
        $file=Join-Path $Cache $entry.file
        if(!(Test-Path -LiteralPath $file -PathType Leaf)) {
            if(!$Fetch){throw "Missing $file. Use the source bundle or pass -Fetch to obtain missing inputs."}
            [void][IO.Directory]::CreateDirectory($Cache)
            $part="$file.$PID.part"
            try {
                Invoke-WebRequest -Uri $entry.url -OutFile $part -TimeoutSec 300
                if((Get-FileHash -LiteralPath $part).Hash -ne $entry.sha256){throw "Download mismatch $file"}
                [IO.File]::Move($part,$file)
            } finally {
                if(Test-Path -LiteralPath $part -PathType Leaf){Remove-Item -LiteralPath $part}
            }
        }
        if((Get-FileHash -LiteralPath $file).Hash -ne $entry.sha256){throw "Input mismatch $file"}
        $entry
    }
}
