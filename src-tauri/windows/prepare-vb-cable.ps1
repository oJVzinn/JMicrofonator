$ErrorActionPreference = "Stop"
$url = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip"
$sha256 = "BC44E8974191A5A2427D6C979E2DAB08DBB09925F3F435DFA2F0BA3E45B6EB90"
$target = Join-Path $PSScriptRoot "../target"
$archive = Join-Path $target "VBCABLE_Driver_Pack46.zip"
$driver = Join-Path $target "vb-cable"

New-Item -ItemType Directory -Force $target | Out-Null
if (!(Test-Path $archive) -or (Get-FileHash $archive).Hash -ne $sha256) {
    Invoke-WebRequest -UseBasicParsing $url -OutFile $archive
}
if ((Get-FileHash $archive).Hash -ne $sha256) {
    throw "SHA-256 mismatch for the official VB-CABLE package."
}

Expand-Archive -Force $archive $driver
