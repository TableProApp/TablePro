param(
    [Parameter(Mandatory = $true)][string] $App,
    [Parameter(Mandatory = $true)][string] $OutputDirectory,
    [Parameter(Mandatory = $true)][string] $Label
)

# Report-only: this script always exits 0 and writes what it could measure.
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$data = Join-Path ([System.IO.Path]::GetTempPath()) ("tablepro-startup-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $data -Force | Out-Null
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$reportPath = Join-Path $OutputDirectory ("startup-windows-$Label.json")
$process = $null
$startupMs = $null
$workingSet = $null
$privateBytes = $null
$failure = $null

function Write-Report {
    $report = [ordered]@{
        version           = 1
        platform          = "windows"
        label             = $Label
        commit            = $env:GITHUB_SHA
        arch              = $env:PROCESSOR_ARCHITECTURE
        startup_ms        = $startupMs
        working_set_bytes = $workingSet
        private_bytes     = $privateBytes
        error             = $failure
    }
    $report | ConvertTo-Json -Compress | Set-Content -Path $reportPath -Encoding UTF8

    if ($env:GITHUB_STEP_SUMMARY) {
        $lines = @("### Cold start report (Windows $Label)", "")
        if ($failure) {
            $lines += "Could not measure: $failure"
        } else {
            $lines += "| Metric | Value |", "| --- | ---: |"
            $lines += "| Time to first window | $startupMs ms |"
            $lines += "| Working set | $([math]::Round($workingSet / 1MB, 1)) MiB |"
            $lines += "| Private bytes | $([math]::Round($privateBytes / 1MB, 1)) MiB |"
        }
        $lines | Add-Content -Path $env:GITHUB_STEP_SUMMARY
    }
}

try {
    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $App
    $startInfo.UseShellExecute = $false
    $startInfo.Environment["TABLEPRO_DATA_DIR"] = $data

    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $process = [System.Diagnostics.Process]::Start($startInfo)
    $deadline = [DateTime]::UtcNow.AddSeconds(90)
    $visible = $false
    while ([DateTime]::UtcNow -lt $deadline) {
        $process.Refresh()
        if ($process.HasExited) {
            throw "the app exited with code $($process.ExitCode)"
        }
        if ($process.MainWindowHandle -ne 0) {
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
            if ($null -ne $window -and -not $window.Current.IsOffscreen) {
                $visible = $true
                break
            }
        }
        Start-Sleep -Milliseconds 25
    }
    if (-not $visible) {
        throw "no visible window within 90 seconds"
    }
    $stopwatch.Stop()
    $startupMs = [math]::Round($stopwatch.Elapsed.TotalMilliseconds)

    Start-Sleep -Milliseconds 500
    $process.Refresh()
    $workingSet = $process.WorkingSet64
    $privateBytes = $process.PrivateMemorySize64
} catch {
    $failure = $_.Exception.Message
} finally {
    if ($null -ne $process -and -not $process.HasExited) {
        $null = $process.CloseMainWindow()
        if (-not $process.WaitForExit(5000)) {
            $process.Kill()
            $process.WaitForExit()
        }
    }
    if ($null -ne $process) {
        $process.Dispose()
    }
    Write-Report
    Remove-Item -LiteralPath $data -Recurse -Force -ErrorAction SilentlyContinue
}

exit 0
