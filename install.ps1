# Installa (o aggiorna) Kelbo 3 dalle release di GitHub, per Windows:
#   irm https://raw.githubusercontent.com/kelbodev/core-rs/main/install.ps1 | iex
# Scarica l'archivio, lo verifica con SHA256SUMS, lo estrae in ~\.kelbo3\app (config.json e il resto
# di ~\.kelbo3 non si toccano, ~\.kelbo di Kelbo 2 nemmeno) e aggiunge la cartella al PATH dell'utente.
# Parametri: -Dir <cartella>, -Version vX.Y.Z, -Service (avvio all'accesso); con irm | iex anche
# come variabili KELBO_DIR, KELBO_VERSION, KELBO_SERVICE=1.
param(
  [string]$Dir = $(if ($env:KELBO_DIR) { $env:KELBO_DIR } else { Join-Path $HOME '.kelbo3\app' }),
  [string]$Version = $env:KELBO_VERSION,
  [switch]$Service = ($env:KELBO_SERVICE -eq '1')
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Repo = 'kelbodev/core-rs'

function Fail($msg) { Write-Host "kelbo: $msg" -ForegroundColor Red; exit 1 }

if ($Version -and $Version -notmatch '^v\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') { Fail "versione non valida: $Version (es. v3.0.0)" }
if (-not [System.IO.Path]::IsPathRooted($Dir)) { Fail '-Dir deve essere un percorso assoluto' }
$arch = $env:PROCESSOR_ARCHITECTURE
if ($arch -ne 'AMD64' -and $arch -ne 'ARM64') { Fail "processore non supportato: $arch" }
# ARM64: l'eseguibile x64 gira in emulazione
$target = 'x86_64-pc-windows-msvc'

if (-not $Version) {
  $latest = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ Accept = 'application/vnd.github+json' }
  $Version = $latest.tag_name
  if (-not $Version) { Fail 'nessuna release di Kelbo trovata' }
}

$name = "kelbo-$Version-$target"
$base = if ($env:KELBO_DOWNLOAD_URL) { $env:KELBO_DOWNLOAD_URL } else { "https://github.com/$Repo/releases/download" }
$url = "$base/$Version"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("kelbo-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  Write-Host "Kelbo $Version per $target"
  Invoke-WebRequest -Uri "$url/$name.zip" -OutFile (Join-Path $tmp "$name.zip")
  Invoke-WebRequest -Uri "$url/SHA256SUMS" -OutFile (Join-Path $tmp 'SHA256SUMS')
  $line = Get-Content (Join-Path $tmp 'SHA256SUMS') | Where-Object { $_ -match "^([0-9a-fA-F]{64})\s+\*?$([regex]::Escape("$name.zip"))$" } | Select-Object -First 1
  if (-not $line) { Fail "$name.zip non è in SHA256SUMS" }
  $expected = ($line -split '\s+')[0].ToLower()
  $got = (Get-FileHash -Algorithm SHA256 (Join-Path $tmp "$name.zip")).Hash.ToLower()
  if ($got -ne $expected) { Fail "checksum di $name.zip sbagliato: installazione annullata" }
  Expand-Archive -Path (Join-Path $tmp "$name.zip") -DestinationPath $tmp
  $src = Join-Path $tmp $name
  if (-not (Test-Path (Join-Path $src 'kelbo.exe'))) { Fail 'archivio senza eseguibile' }

  # solo i file della release: il resto della cartella resta com'è
  New-Item -ItemType Directory -Force -Path $Dir | Out-Null
  foreach ($f in 'kelbo.exe', 'kelbo-shell.exe', 'extensions', 'RELEASE', 'README.md', 'LICENSE') {
    $from = Join-Path $src $f
    if (Test-Path $from) {
      $to = Join-Path $Dir $f
      if (Test-Path $to) {
        # l'eseguibile in uso non si cancella, ma si rinomina
        $old = "$to.old-" + [guid]::NewGuid()
        Move-Item -Path $to -Destination $old
        Remove-Item -Recurse -Force $old -ErrorAction SilentlyContinue
      }
      Move-Item -Path $from -Destination $to
    }
  }
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

$path = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not (($path -split ';') -contains $Dir)) {
  [Environment]::SetEnvironmentVariable('Path', (@($path, $Dir) | Where-Object { $_ }) -join ';', 'User')
  Write-Host "$Dir aggiunta al PATH (vale nei terminali aperti da adesso)"
}
Write-Host "Installato in $Dir"
if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
  Write-Host 'Node.js non trovato: serve per le estensioni in JavaScript (quelle incluse comprese)'
}
if ($Service) {
  & (Join-Path $Dir 'kelbo.exe') service install
} else {
  Write-Host "Avvio: kelbo   (all'accesso: kelbo service install)"
}
