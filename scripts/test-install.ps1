[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "Executable does not exist: $ExePath"
}

$file = Get-Item -LiteralPath $ExePath
if ($file.Length -le 0) {
    throw "Executable is empty: $ExePath"
}

$proc = Start-Process -FilePath $file.FullName -ArgumentList "--install-status" -Wait -PassThru -NoNewWindow
if ($proc.ExitCode -ne 0) {
    throw "Installer status command failed with exit code $($proc.ExitCode)"
}

Write-Host "Windows executable and installer status entrypoint validated: $($file.FullName)"
