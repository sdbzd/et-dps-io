# Windows PowerShell 5.1. Reads only the four named QA fixtures.
param([switch]$SourceOnly)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$exe = Join-Path $root 'reader\et-dps-io.exe'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$out = Join-Path $root ('check-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($out)
$cases = [ordered]@{
    'book.xlsx'  = @('XLSX', 'd57b4e0208e72c83fb0267095ad9427c2de480d6a98ed7aff962e63d8e8fe3ce')
    'deck.pptx'  = @('PPTX', 'e8db6090d8d4026ba4860e83c5f7dbd5322b3f0abc5951ca97c132b23b5a2a0a')
    'native.et'  = @('BIFF', $null)
    'native.dps' = @('PPT', $null)
}
$report = [ordered]@{
    source_only = [bool]$SourceOnly
    utc = [DateTime]::UtcNow.ToString('o')
    windows = [Environment]::OSVersion.VersionString
    wps_reopen = 'not verified by this script'
    status = 'blocked'
    documents = [ordered]@{}
}

function Invoke-Reader([string]$name) {
    $p = [Diagnostics.Process]::new()
    try {
        $p.StartInfo.FileName = $exe
        $p.StartInfo.WorkingDirectory = $root
        $p.StartInfo.Arguments = $name
        $p.StartInfo.UseShellExecute = $false
        $p.StartInfo.RedirectStandardOutput = $true
        $p.StartInfo.RedirectStandardError = $true
        $p.StartInfo.StandardOutputEncoding = $utf8
        $p.StartInfo.StandardErrorEncoding = $utf8
        [void]$p.Start()
        $stdout = $p.StandardOutput.ReadToEndAsync()
        $stderr = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit(45000)) {
            $p.Kill()
            throw 'reader timeout (45s)'
        }
        $raw = $stdout.GetAwaiter().GetResult()
        $err = $stderr.GetAwaiter().GetResult()
        [IO.File]::WriteAllText((Join-Path $out ($name + '.stdout.txt')), $raw, $utf8)
        if ($err) { [IO.File]::WriteAllText((Join-Path $out ($name + '.stderr.txt')), $err, $utf8) }
        if ($p.ExitCode -ne 0) { throw "reader exit $($p.ExitCode), see stdout and stderr" }
        return $raw
    } finally { $p.Dispose() }
}

function Test-Book($doc, $checks, $native) {
    $checks.sheetCount = $doc.sheets.Count -eq 2
    if (-not $checks.sheetCount) { return }
    $a, $b = $doc.sheets
    $v = $a.cells
    $checks.names = $a.name -ceq '销售' -and $b.name -ceq '隐藏'
    $checks.hidden = $b.state -ceq 'hidden' -and $b.cells.C3.value -ceq '隐藏数据-42'
    $checks.labels = $v.A1.value -ceq '华东' -and $v.A2.value -ceq '合计'
    $checks.marker = $v.A4.value -ceq 'WPS-RC1-784cf0a'
    $checks.inputs = $v.B1.value -is [ValueType] -and $v.C1.value -is [ValueType] -and
        $v.B1.value -isnot [bool] -and $v.C1.value -isnot [bool] -and $v.B1.value -eq 12 -and $v.C1.value -eq 3
    $checks.boolean = $v.E1.value -is [bool] -and $v.E1.value
    $checks.merge = $a.merges -ccontains 'A2:C2'
    $checks.formula = $v.D1.formula -ceq '=B1*C1'
    # The synthetic OOXML file deliberately has no cached result.
    if ($native) { $checks.cache = $v.D1.value -is [ValueType] -and $v.D1.value -isnot [bool] -and $v.D1.value -eq 36 }
    $checks.comment = $a.comments.A1.text -ceq '批注验证-RC1'
    $checks.author = $a.comments.A1.author -ceq 'ETDPS-QA'
}

function Get-SlideText($page) {
    foreach ($s in @($page.outline) + @($page.drawing)) { if ($s) { $s.Trim() } }
    foreach ($shape in $page.shapes) {
        if ($shape.text) { $shape.text.Trim() }
        foreach ($row in $shape.table) { foreach ($cell in $row) { $cell.Trim() } }
    }
}

function Test-Deck($doc, $checks) {
    $checks.slideCount = $doc.slides.Count -eq 2
    if (-not $checks.slideCount) { return }
    $a, $b = $doc.slides
    $first = @(Get-SlideText $a)
    $second = @(Get-SlideText $b)
    $checks.order = $first -ccontains '第一页' -and $second -ccontains '摘要'
    $checks.marker = $first -ccontains 'WPS-RC1-784cf0a'
    $checks.notes = @($b.notes | ForEach-Object { ([string]$_).Trim() }) -ccontains '演讲备注'
    $checks.tableText = $second -ccontains '区域' -and $second -ccontains '合计' -and
        $second -ccontains '华东' -and $second -ccontains '表格-36'
    if ($doc.format -in 'PPTX','PPT') {
        $checks.tableGrid = $false
        foreach ($shape in $b.shapes) {
            $t = $shape.table
            if ($t.Count -eq 2 -and $t[0].Count -eq 2 -and $t[1].Count -eq 2 -and
                $t[0][0] -ceq '区域' -and $t[0][1] -ceq '合计' -and
                $t[1][0] -ceq '华东' -and $t[1][1] -ceq '表格-36') { $checks.tableGrid = $true }
        }
    }
}

try {
    $build = [IO.File]::ReadAllText((Join-Path $root 'reader\BUILD.json'), $utf8) | ConvertFrom-Json
    $report.commit = $build.commit
    $report.sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    if ($report.sha256 -ne $build.sha256) { throw 'reader SHA256 mismatch' }
    $report.version = (Invoke-Reader '--version').Trim()
    if ($report.version -cne "et-dps-io $($build.version)") { throw 'reader version mismatch' }
    $report.status = 'reader_checks_passed'
    foreach ($name in $cases.Keys) {
        if ($SourceOnly -and $name -like 'native.*') { continue }
        $result = [ordered]@{ status = 'blocked'; checks = [ordered]@{} }
        $report.documents[$name] = $result
        try {
            $path = Join-Path $root $name
            if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw 'file missing' }
            $expected, $hash = $cases[$name]
            $native = -not $hash
            $result.sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            if ($hash -and $result.sha256 -ne $hash) { throw 'source fixture SHA256 mismatch' }
            $stream = [IO.File]::OpenRead($path)
            try {
                $buf = [byte[]]::new(16)
                $n = $stream.Read($buf, 0, 16)
                $result.header = [BitConverter]::ToString($buf, 0, $n).Replace('-', '')
            } finally { $stream.Dispose() }
            $result.container = if ($result.header.StartsWith('D0CF11E0A1B11AE1')) { 'CFB' }
                                elseif ($result.header.StartsWith('504B0304')) { 'ZIP' }
                                else { 'unknown' }
            $checks = $result.checks
            $checks.container = if ($native) { $result.container -eq 'CFB' } else { $result.container -eq 'ZIP' }
            $result.status = 'failed'
            $doc = (Invoke-Reader $name) | ConvertFrom-Json
            $checks.unchanged = $result.sha256 -eq (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            $result.format = $doc.format
            $checks.format = $doc.format -ceq $expected
            $checks.identity = $doc.file -ceq $name -and $doc.scope -ceq 'partial' -and -not $doc.error
            if ($expected -in 'XLSX','BIFF') { Test-Book $doc $checks $native }
            else { Test-Deck $doc $checks }
            $result.failed = @($checks.Keys | Where-Object { $checks[$_] -ne $true })
            if (-not $result.failed.Count) { $result.status = 'reader_checks_passed' }
        } catch { $result.error = $_.Exception.Message }
        if ($result.status -ne 'reader_checks_passed') { $report.status = 'review_required' }
        Write-Host "$name $($result.status) $($result.failed -join ',') $($result.error)"
    }
} catch { $report.error = $_.Exception.Message; $report.status = 'blocked' }
$file = Join-Path $out 'report.json'
[IO.File]::WriteAllText($file, ($report | ConvertTo-Json -Depth 10), $utf8)
Write-Host $file
if ($report.status -ne 'reader_checks_passed') { exit 1 }
exit 0
