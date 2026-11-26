# Plays the current source on your own Skyrim install. Cargo reuses the last build.
# Extra arguments go to the game, e.g.  .\play.ps1 --cell 5 -11 --radius 4
# Runs from the project folder, so tune.txt (live tuning) lives here.
Set-Location $PSScriptRoot
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $env:TEMP 'kiln-target' }
$targetDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($targetDir)
$bash = "C:\Program Files\Git\bin\bash.exe"
& $bash -c 'CARGO_TARGET_DIR="$1" bash kiln/build.sh build --release -p kiln-app' -- ($targetDir.Replace('\', '/'))
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$exe = Join-Path $targetDir 'release\kiln-app.exe'
& $exe @args
exit $LASTEXITCODE
