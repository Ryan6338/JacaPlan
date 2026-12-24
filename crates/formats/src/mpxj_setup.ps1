$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$archive = Join-Path (Get-Location).Path 'mpxj.zip'
$url = 'https://github.com/joniles/mpxj/releases/download/v16.12.0/mpxj-16.12.0.zip'
$sha256 = 'bcb5b230a1677d8e3ffc1e9b49715d64e0a6b4b10be06589f92ce6e74865666a'
Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive -TimeoutSec 180
$stream = [IO.File]::OpenRead($archive)
$hasher = [Security.Cryptography.SHA256]::Create()
try {
    $actual = [BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-', '')
} finally {
    $hasher.Dispose()
    $stream.Dispose()
}
if ($actual -ne $sha256) {
    throw 'The MPXJ download did not match the pinned SHA-256 checksum.'
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($archive, (Get-Location).Path)
if (!(Test-Path -LiteralPath 'mpxj/mpxj.jar' -PathType Leaf) -or
    !(Test-Path -LiteralPath 'mpxj/lib' -PathType Container)) {
    throw 'The MPXJ distribution is missing mpxj.jar or lib/.'
}
