# Starts the title with the settings this fork is played with (README.md, "How to run it").
# It runs as the Series S, at 1280x720.
#   scripts\play.ps1 -Exe <path of your own copy's executable>
# -Safe         without the newer, faster ways (the first thing to try when something is wrong)
# -RayTracing   the title's own ray-traced indirect light: lit interiors, about a third slower
# -Build        target\diag (the default, the build all measurements are of) or target\release
# -More         other settings: -More @{CTAVI_PANEL='1'}
# Device-removed data keeps page faults only (CTAVI_D3D12_DRED=faults): the runtime's breadcrumbs
# after every command (=light) cost an RTX 2080 Ti about 37 ms of card time a frame. For a device
# loss: -More @{CTAVI_D3D12_DRED='light'}
# Run it from a normal window, not as administrator: the driver then keeps its shader cache elsewhere.
# These are the settings docs\findings.md was measured with. scripts\play-nvidia.ps1 and ctavi.exe play set
# more since (the heaps' records at the submit, write-combined copies left on the card, the texture pool's): to
# compare with those, pass them with -More.
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$Safe,
    [switch]$RayTracing,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [hashtable]$More = @{}
)
$settings = @{
    CTAVI_TEXTURE_NO_WAIT = '1'; CTAVI_RELAY = '2'; CTAVI_WIDE_BACK = '1'; CTAVI_CARD_REHASH_RUNS = '1'
    CTAVI_JOIN_COPIES = '1'; CTAVI_INDIRECT_WINDOW = '1'; CTAVI_RELAY_COPY = '1'; CTAVI_CARD_STEPS = '2'
    CTAVI_INDIRECT_BATCH = '2'; CTAVI_MAP_THREADS = '1'; CTAVI_TITLE_PRIORITIES = '0'; CTAVI_CARD_AWAKE = '0'
    CTAVI_SHOW_AFTER = '1'; CTAVI_AMBIENT = '0.8'; CTAVI_D3D12_DRED = 'faults'; CTAVI_SKIP_PIPELINES = 'none'
    CTAVI_DISPLAY_MODE = '1280x720'
}
if ($Safe) {
    $settings.CTAVI_UNDER_WIDE = '0'; $settings.CTAVI_LAND_ECHO = '0'
} else {
    $settings.CTAVI_THIN = '1'; $settings.CTAVI_JOIN_PARTS = '8'; $settings.CTAVI_UPLOAD_AHEAD = '1'
}
if ($RayTracing) { $settings.CTAVI_BVH_BUILDER = '1' }
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }

$ctavi = Join-Path $PSScriptRoot "..\target\$Build\ctavi.exe"
if (-not (Test-Path $ctavi)) { Write-Host "No $ctavi. Build it first (README.md)."; exit 1 }
if (-not (Test-Path $Exe)) { Write-Host "No $Exe."; exit 1 }
# (Other settings left over in this window go; where your files are, and which card, stay: the launcher's KEPT,
# apps\ctavi\src\play.rs. Without CTAVI_HOME here the files went to %LOCALAPPDATA%, #751.)
$paths = 'CTAVI_MENU_PAD', 'CTAVI_HOME', 'CTAVI_ADAPTER', 'CTAVI_CONFIG', 'CTAVI_GAME_DIR', 'CTAVI_CACHE_DIR', 'CTAVI_DATA_DIR', 'CTAVI_STREAMLINE_DIR', 'CTAVI_FIDELITYFX_DIR', 'CTAVI_LOG'
Get-ChildItem Env:CTAVI_* | Where-Object { $_.Name -notin $paths } | ForEach-Object { Remove-Item "Env:$($_.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }
$Exe = (Resolve-Path $Exe).Path
Push-Location (Join-Path $PSScriptRoot '..')   # ctavi.toml is looked for here
try { & $ctavi run $Exe --console series-s --execute } finally { Pop-Location }
exit $LASTEXITCODE
