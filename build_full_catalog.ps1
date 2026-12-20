param(
    [string]$ArchivePath = ""
)
$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
$exe = Join-Path $root "src-tauri\target\release\build_catalog.exe"
if (-not (Test-Path $exe)) {
    Write-Host "Kompiluje build_catalog.exe..." -ForegroundColor Cyan
    Set-Location (Join-Path $root "src-tauri")
    cargo build --release --bin build_catalog
    if ($LASTEXITCODE -ne 0) { throw "Nie udalo sie skompilowac build_catalog.exe!" }
    Set-Location $root
}
if (-not $ArchivePath -or -not (Test-Path $ArchivePath)) {
    Write-Host "1) Pobierz z https://data.ppy.sh/ najnowszy plik *_osu_files.tar.bz2 (~4 GB)." -ForegroundColor Cyan
    Write-Host "2) Potem pusc: & '$PSCommandPath' -ArchivePath 'C:\sciezka\do\pliku.tar.bz2'" -ForegroundColor Yellow
    Start-Process "https://data.ppy.sh/"
    exit 0
}
$tmp = Join-Path $env:TEMP "osu_full_dump_extract"
if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force }
New-Item -ItemType Directory -Path $tmp | Out-Null
Write-Host "[1/2] Rozpakowuje $ArchivePath (moze potrwac kilka minut)..." -ForegroundColor Cyan
tar -xf $ArchivePath -C $tmp
if ($LASTEXITCODE -ne 0) { throw "tar nie dal rady rozpakowac archiwum!" }

$outGz = Join-Path $root "catalog_4k.json.gz"
Write-Host "[2/2] Buduje pelny katalog 4K z rosu-pp + mania-tracker dan-calc..." -ForegroundColor Cyan
& $exe $tmp $outGz
if ($LASTEXITCODE -ne 0) { throw "build_catalog.exe zakonczyl sie bledem!" }

$mb = [math]::Round((Get-Item $outGz).Length / 1MB, 2)
Write-Host "`nSUKCES! Wygenerowano: $outGz ($mb MB)" -ForegroundColor Green
Write-Host "Wrzuc ten plik przez Edit release na GitHub Releases!" -ForegroundColor Yellow
Remove-Item $tmp -Recurse -Force