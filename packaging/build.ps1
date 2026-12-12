<#
.SYNOPSIS
Compila las aplicaciones de ROMKit a partir del código de `src/rust`.

.DESCRIPTION
Sin argumentos compila todas. Los archivos intermedios quedan en `build/` y cada
aplicación se publica en `dist/<app>/` solo después de compilarla y de que
`--smoke-test` confirme que su ventana WebView2 carga la interfaz. La prueba se
ejecuta con APPDATA, LOCALAPPDATA y el perfil de usuario en una carpeta temporal,
para no tocar la configuración de quien compila.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File packaging/build.ps1
.EXAMPLE
powershell -ExecutionPolicy Bypass -File packaging/build.ps1 studio translator
#>
param([Parameter(ValueFromRemainingArguments = $true)][string[]]$Apps)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Work = Join-Path $Root 'build\packaging'
$Dist = Join-Path $Root 'dist'
$Manifest = Join-Path $Root 'src\rust\Cargo.toml'

# app -> paquete de Cargo, ejecutable publicado y licencia que lo acompaña.
$Catalog = [ordered]@{
    'studio'        = @{ Package = 'studio';        Output = 'ROMKit Studio.exe';       License = 'LICENSE' }
    'translator'    = @{ Package = 'translator';    Output = 'ROMKit Translator.exe';   License = 'LICENSE' }
    'scraper'       = @{ Package = 'scraper';       Output = 'ROMKit Scraper.exe';      License = $null }
    'm3u-organizer' = @{ Package = 'm3u-organizer'; Output = 'Retro M3U Organizer.exe'; License = 'src\rust\crates\m3u-organizer\LICENSE' }
    'gestor-roms'   = @{ Package = 'gestor-roms';   Output = 'GestorRoms.exe';          License = $null }
}

function Remove-WhenReleased([string]$Path, [int]$TimeoutSeconds = 15) {
    # Los procesos auxiliares de WebView2 tardan un poco en soltar sus archivos.
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while (Test-Path -LiteralPath $Path) {
        try { Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop; return }
        catch {
            if ((Get-Date) -gt $deadline) {
                Write-Warning "No se pudo borrar $Path; está en build/ y puede borrarse después"
                return
            }
            Start-Sleep -Milliseconds 500
        }
    }
}

function Invoke-Cargo([string]$Package, [string]$Output, [string]$Staging) {
    & cargo build --release --locked --manifest-path $Manifest -p $Package
    if ($LASTEXITCODE -ne 0) { throw "${Package}: cargo build falló ($LASTEXITCODE)" }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Split-Path $Manifest) 'target' }
    if (-not [System.IO.Path]::IsPathRooted($target)) { $target = Join-Path (Split-Path $Manifest) $target }
    New-Item -ItemType Directory -Force $Staging | Out-Null
    Copy-Item -LiteralPath (Join-Path $target "release\$Package.exe") -Destination (Join-Path $Staging $Output)
}

function Test-Window([string]$App, [string]$Executable) {
    $reports = Join-Path $Work 'smoke'
    New-Item -ItemType Directory -Force $reports | Out-Null
    $sandbox = Join-Path $reports ([System.IO.Path]::GetRandomFileName())
    try {
        $roms = Join-Path $sandbox 'roms\Sistema'
        foreach ($dir in @($roms, 'AppData', 'LocalAppData', 'Profile\Documents')) {
            $full = if ([System.IO.Path]::IsPathRooted($dir)) { $dir } else { Join-Path $sandbox $dir }
            New-Item -ItemType Directory -Force $full | Out-Null
        }
        $marker = Join-Path $sandbox 'ready.json'
        $arguments = @()
        if ($App -eq 'gestor-roms') { $arguments += @("`"$(Split-Path $roms)`"", '--port', '8890') }
        $arguments += @('--smoke-test', "`"$marker`"")

        $info = New-Object System.Diagnostics.ProcessStartInfo
        $info.FileName = $Executable
        $info.Arguments = $arguments -join ' '
        $info.WorkingDirectory = $sandbox
        $info.UseShellExecute = $false
        # Configuración, cachés y datos de WebView2 van a la carpeta temporal, no a los del usuario.
        $info.EnvironmentVariables['APPDATA'] = Join-Path $sandbox 'AppData'
        $info.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $sandbox 'LocalAppData'
        $info.EnvironmentVariables['USERPROFILE'] = Join-Path $sandbox 'Profile'
        $process = [System.Diagnostics.Process]::Start($info)
        if (-not $process.WaitForExit(60000)) {
            $process.Kill()
            throw "$(Split-Path -Leaf $Executable): la prueba de arranque no terminó en 60 s"
        }
        if ($process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $marker)) {
            throw "$(Split-Path -Leaf $Executable): no se confirmó la carga de la interfaz en WebView2"
        }
        $report = Get-Content -LiteralPath $marker -Raw -Encoding UTF8 | ConvertFrom-Json
        $leftovers = @(Get-ChildItem -LiteralPath (Split-Path $Executable) -Filter '*.WebView2' -ErrorAction SilentlyContinue)
    }
    finally { Remove-WhenReleased $sandbox }

    $served = ($App -ne 'gestor-roms') -or ([string]$report.url).StartsWith('http://127.0.0.1:')
    if (-not $report.ready -or $report.platform -ne 'windows' -or -not $served) {
        throw "$(Split-Path -Leaf $Executable): informe de arranque incompleto: $($report | ConvertTo-Json -Compress)"
    }
    if ($leftovers.Count) {
        throw "$(Split-Path -Leaf $Executable): WebView2 escribió datos junto al ejecutable: $($leftovers.Name -join ', ')"
    }
    $report | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $reports "$App.json") -Encoding UTF8
    Write-Host "ARRANQUE VERIFICADO: $(Split-Path -Leaf $Executable) · WebView2 $($report.webview2) · $($report.platform)"
}

function Build-App([string]$App) {
    $spec = $Catalog[$App]
    $staging = Join-Path $Work "$App\staging"
    Remove-WhenReleased $staging
    Invoke-Cargo $spec.Package $spec.Output $staging
    if ($spec.License) { Copy-Item -LiteralPath (Join-Path $Root $spec.License) -Destination (Join-Path $staging 'LICENSE') }
    $executable = Join-Path $staging $spec.Output
    if (-not (Test-Path -LiteralPath $executable)) { throw "${App}: no se generó $executable" }
    Test-Window $App $executable
    $destination = Join-Path $Dist $App
    if (Test-Path -LiteralPath $destination) { Remove-Item -LiteralPath $destination -Recurse -Force }
    New-Item -ItemType Directory -Force $Dist | Out-Null
    Move-Item -LiteralPath $staging -Destination $destination
    Write-Host "PUBLICADO: dist\$App"
}

if (-not $Apps -or $Apps -contains 'all') { $Apps = @($Catalog.Keys) }
foreach ($app in $Apps) {
    if (-not $Catalog.Contains($app)) {
        throw "App desconocida: $app. Usa $(@($Catalog.Keys) -join ', ') o all."
    }
}
foreach ($app in ($Apps | Select-Object -Unique)) { Build-App $app }
