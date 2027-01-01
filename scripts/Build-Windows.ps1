# Windows x64 release build. All outputs live outside the source and user profiles.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$RuntimeSource,
    [ValidateRange(1,32)][int]$Jobs=4,
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if ($root.StartsWith($repo + '\', [StringComparison]::OrdinalIgnoreCase) -or (Test-Path -LiteralPath $root)) {
    throw 'Select a new output directory outside this source checkout.'
}
if ($Offline -and !$RuntimeSource) { throw 'Offline builds require -RuntimeSource.' }
if ($RuntimeSource) { $runtime = (Get-Item -LiteralPath $RuntimeSource).FullName }
[void][IO.Directory]::CreateDirectory($root)
$env:TEMP = [IO.Directory]::CreateDirectory((Join-Path $root 'temp')).FullName
$env:TMP = $env:TEMP
$env:LARP_EMBED_ACH_ICONS_DIR = $null
$env:TEQUILA_TEST_REFERENCE = $null
$env:TEQUILA_NATIVE_DIR = $null
$env:TEQUILA_NATIVE_LIST = $null
$env:TEQUILA_NATIVE_D3D12 = $null
$env:TEQUILA_BUILD_ID = [guid]::NewGuid().ToString('N').Substring(0,12) + '-' + [DateTime]::UtcNow.ToString('yyyyMMddHHmmss')
$env:CARGO_BUILD_JOBS = "$Jobs"
if ($Offline) { $env:CARGO_NET_OFFLINE='true' }
if (!$env:DXC) {
    $env:DXC = (Get-ChildItem -Path 'C:\Program Files (x86)\Windows Kits\10\bin\10.*\x64\dxc.exe' | Sort-Object FullName -Descending | Select-Object -First 1).FullName
}
if (!$env:DXC) { throw 'Set DXC to dxc.exe from the Windows SDK.' }
$env:PATH = "$(Split-Path $env:DXC);$env:USERPROFILE\.cargo\bin;$env:PATH"
function Invoke-BuildTool([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE) { throw "$Program exited with $LASTEXITCODE" }
}
if (!$RuntimeSource) {
    $runtime=Join-Path $root 'runtime-input'
    & (Join-Path $repo 'scripts\get-runtimes.ps1') -Destination $runtime -Components D3D12,XeSS,SDL3
}
$pins = Get-Content -Raw -LiteralPath (Join-Path $repo 'packaging\runtimes.json') | ConvertFrom-Json
foreach ($item in $pins.psobject.Properties) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $runtime $item.Name) -Algorithm SHA256).Hash
    if ($hash -ne $item.Value) { throw "Runtime does not match the manifest: $($item.Name)" }
}
$inputStream = [IO.File]::OpenRead((Join-Path $repo 'packaging\carry.pipelines.gz'))
try {
    $stream = [IO.Compression.GZipStream]::new($inputStream, [IO.Compression.CompressionMode]::Decompress)
    try {
        $dest = [IO.File]::Create((Join-Path $root 'carry.pipelines'))
        try { $stream.CopyTo($dest) } finally { $dest.Dispose() }
    } finally { $stream.Dispose() }
} finally { $inputStream.Dispose() }
if ((Get-FileHash -LiteralPath "$root\carry.pipelines").Hash -ne '69F87E64498903FC3528BA0810F1B44ACE05A521F9430180753D03BE3EADF06E') {
    throw 'Unexpected pipeline descriptor list'
}
$user = [Environment]::GetFolderPath('UserProfile')
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$user\.cargo" }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$user\.rustup" }
$baseFlags = @('-C','link-arg=/PDBALTPATH:%_PDB%',"--remap-path-prefix=$user=~","--remap-path-prefix=$root=package","--remap-path-prefix=$repo=tequila","--remap-path-prefix=$rustup=rustup","--remap-path-prefix=$cargo=cargo")
$env:RUSTFLAGS = $null
$env:CARGO_ENCODED_RUSTFLAGS = (@('-C','target-cpu=x86-64-v3')+$baseFlags) -join [char]31
$env:CC_SHELL_ESCAPED_FLAGS = '1'
$env:CFLAGS = "'/d1trimfile:$repo\'"
$triple = 'x86_64-pc-windows-msvc'
Push-Location -LiteralPath $repo
try {
    Set-Location -LiteralPath "$repo\launcher"
    $ci = @('ci','--no-audit','--no-fund','--ignore-scripts')
    if ($Offline) { $ci += '--offline' }
    Invoke-BuildTool 'npm.cmd' $ci
    Invoke-BuildTool 'npm.cmd' @('run','build')
    Set-Location -LiteralPath "$repo\native"
    $env:CARGO_TARGET_DIR = "$root\build\native"
    Invoke-BuildTool cargo @('build','--release','--locked','-p','tequila-game','--lib','--target',$triple)
    Invoke-BuildTool cargo @('build','--release','--locked','-p','tequila-game','--bin','tequila-native','--target',$triple)
    Set-Location -LiteralPath $repo
    $env:CARGO_TARGET_DIR = "$root\build\host"
    $env:TEQUILA_NATIVE_DIR = "$root\build\native\$triple\release"
    $env:TEQUILA_NATIVE_LIST = "$root\carry.pipelines"
    $env:TEQUILA_NATIVE_D3D12 = "$runtime\D3D12\D3D12Core.dll"
    Invoke-BuildTool cargo @('build','--release','--locked','-p','larp','--features','native-pack','--bin','tequila','--target',$triple)
    $env:TEQUILA_NATIVE_DIR = $null
    $env:TEQUILA_NATIVE_LIST = $null
    $env:TEQUILA_NATIVE_D3D12 = $null
    Set-Location -LiteralPath "$repo\launcher\src-tauri"
    $env:CARGO_ENCODED_RUSTFLAGS = $baseFlags -join [char]31
    $env:CARGO_TARGET_DIR = "$root\build\launcher"
    Invoke-BuildTool cargo @('test','--release','--locked','--','public_install','runtimes::tests::','process::tests::private','config_round_trips_paths_launch_and_palette','the_right_folder_is_found','the_game_check_says','ps5_pro_preset_restores_defaults','--test-threads=1')
    Invoke-BuildTool cargo @('build','--release','--locked')
    Set-Location -LiteralPath $repo
    Invoke-BuildTool node @("$repo\scripts\package-windows.cjs",$root,$runtime,"$root\Cuba-Libre-v4.6.0",$env:TEQUILA_BUILD_ID)
    Write-Output "Ready at $root\Cuba-Libre-v4.6.0\Cuba Libre.exe"
} finally { Pop-Location }
