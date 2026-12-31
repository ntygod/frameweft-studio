# Copy unmodified Windows dependencies only. The resolver also needs index
# entries (not archives) for the other targets referenced in Cargo.lock.
function Write-LockedRegistry([string]$Root,[string]$CargoHome,[object[]]$Packages,[string]$Destination) {
    $needed=@{}
    foreach($p in $Packages){if($p.source){$needed["$($p.name)-$($p.version)"]=$true}}
    $registry=Join-Path $CargoHome 'registry'
    $index=Get-ChildItem -LiteralPath "$registry/index" -Directory |
        Where-Object { $_.Name -like 'index.crates.io-*' -and (Test-Path -LiteralPath "$($_.FullName)/.cache") } |
        Select-Object -First 1
    if(!$index){throw 'Use a crates.io sparse registry populated by cargo metadata --locked.'}
    $prefix="$registry/cache/$($index.Name)"
    $lock=Get-Content -LiteralPath "$Root/Cargo.lock" -Raw
    $records=[regex]::Matches($lock,'(?m)^name = "([A-Za-z0-9_-]+)"\r?\nversion = "([0-9A-Za-z.+_-]+)"\r?\nsource = "registry\+https://github\.com/rust-lang/crates\.io-index"\r?\nchecksum = "([a-f0-9]{64})"')
    $lookup=@{}
    foreach($rec in $records){
        $n=$rec.Groups[1].Value
        $v=$rec.Groups[2].Value
        $sha=$rec.Groups[3].Value
        $key="$n-$v"
        $path=switch($n.Length){
            1 {"1/$n"}
            2 {"2/$n"}
            3 {"3/$($n[0])/$n"}
            default {"$($n.Substring(0,2))/$($n.Substring(2,2))/$n"}
        }
        $path=$path.ToLowerInvariant()
        $data=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes("$($index.FullName)/.cache/$path"))
        $parts=$data.Split([char]0)
        $j=[Array]::IndexOf($parts,$v)
        if($j -lt 0){throw "No source index record for $key"}
        $line=$parts[$j+1]
        $r=$line | ConvertFrom-Json -AsHashtable
        if($r.name -cne $n -or $r.vers -cne $v -or $r.cksum -ne $sha){throw "Wrong source index record for $key"}
        if(!$lookup.ContainsKey($path)){$lookup[$path]=@()}
        $lookup[$path]+=$line
        if($needed.ContainsKey($key)){
            $crate="$prefix/$key.crate"
            if((Get-FileHash -LiteralPath $crate).Hash -ne $sha){throw "Cargo.lock mismatch for $key"}
            [void][IO.Directory]::CreateDirectory($Destination)
            Copy-Item -LiteralPath $crate -Destination $Destination
            Write-Output (Join-Path $Destination "$key.crate")
            $needed.Remove($key)
        }
    }
    if($needed.Count){throw "Unresolved crates: $($needed.Keys -join ', ')"}
    foreach($path in $lookup.Keys){
        $dest="$Destination/index/$path"
        [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
        [IO.File]::WriteAllText($dest,($lookup[$path] -join [char]10)+[char]10)
        Write-Output $dest
    }
}
