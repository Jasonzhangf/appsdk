$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
cargo install --path (Join-Path $repoRoot 'rust') --force --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& appsdk install-assets --source $repoRoot @args
exit $LASTEXITCODE
