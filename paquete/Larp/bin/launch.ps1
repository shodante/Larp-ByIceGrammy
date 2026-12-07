# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video.
#
# The game's folder is read from game-dir.txt (configure.cmd writes it), the frame-rate cap and the
# stream budget from options.ini, both in the package's folder, at each launch. The shader cache, the
# game's saves and settings, and the log stay there too: cache\, data\, logs\play.log (written anew at
# each launch).
# Cambio (Ice Grammy): la intro se reproduce siempre; para saltarla, series-s.cmd -SkipIntro.
param([switch]$Intro, [switch]$SkipIntro, [switch]$SeriesS, [switch]$Precompile)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin

$gameFile = Join-Path $here 'game-dir.txt'
if (-not (Test-Path $gameFile)) { throw 'no game-dir.txt: run configure.cmd first' }
$gameDir = (Get-Content $gameFile -TotalCount 1).Trim()
$title = Join-Path $gameDir 'game_scarlett_master.exe'
if (-not (Test-Path $title)) { throw "no game at ${title}: run configure.cmd again" }

# options.ini: `key = value` lines, `;` starts a comment. A key left out keeps the value below.
$ini = Join-Path $here 'options.ini'
$opt = @{ frame_rate = 'menu'; stream_budget = 'default'; dlss_preset = 'default'; controles = 'auto' }
if (Test-Path $ini) {
    foreach ($line in Get-Content $ini) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if (-not $t) { continue }
        $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
        if ($null -eq $v -or -not $opt.ContainsKey($k)) { throw "${ini}: not an option: $line" }
        $opt[$k] = $v
    }
}
if ($opt['frame_rate'] -notin 'menu', '30', '40', '60') {
    throw "${ini}: frame_rate is 30, 40 or 60, not $($opt['frame_rate'])"
}
if ($opt['controles'] -notin 'auto', 'teclado', 'mando') {
    throw "${ini}: controles is auto, teclado or mando, not $($opt['controles'])"
}
if ($opt['dlss_preset'] -notmatch '^(default|[a-o])$') {
    throw "${ini}: dlss_preset is default or a letter (as k or m), not $($opt['dlss_preset'])"
}
if ($opt['stream_budget'] -notmatch '^(default|auto|[1-9][0-9]{0,6})$') {
    throw "${ini}: stream_budget is default, auto or a number of MB (as 2000), not $($opt['stream_budget'])"
}

# Only these switches: none taken over from the shell this is started in.
Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
# Cambio (Ice Grammy): sin frame_rate en options.ini, el limite se elige en el menu del juego.
if ($opt['frame_rate'] -ne 'menu') { $env:LARP_FRAME_RATE = $opt['frame_rate'] }
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
# Preset de DLSS (options.ini dlss_preset): default = M. K es el modelo anterior, mas liviano para la tarjeta.
if ($opt['dlss_preset'] -ne 'default') { $env:LARP_DLSS_PRESET = $opt['dlss_preset'].ToUpperInvariant() }
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$env:LARP_DS_TRIGGERS = '1'
# Controles (options.ini controles): teclado = mouse y teclado siempre, con iconos de teclas;
# mando = control (Xbox o PlayStation), con sus iconos; auto = teclado hasta que uses un control,
# y los iconos del control si esta conectado al abrir el juego.
switch ($opt['controles']) {
    'teclado' { $env:LARP_CONTROLS = 'mnk'; $env:LARP_PROMPTS = 'keys' }
    'mando' { $env:LARP_CONTROLS = 'pad'; $env:LARP_PROMPTS = 'auto' }
    default { $env:LARP_CONTROLS = 'auto'; $env:LARP_PROMPTS = 'auto' }
}
$env:LARP_TRAINER = '1'

# --- Ajustes de Ice Grammy (probados en laptop Ryzen 7 + RTX 4050 6 GB; los 'auto' se adaptan a tu PC) ---
# Menus en espanol.
$env:LARP_LANGUAGE = 'es'
# Ventana sin bordes a pantalla completa.
$env:LARP_DISPLAY_MODE = 'borderless'
# Compilacion de shaders en segundo plano con menos hilos (medium en vez de high 75%),
# para quitarle menos CPU al juego, que es el limite en esta laptop.
$env:LARP_PRELOAD_THREADS = 'medium'
# PRUEBA 2 (quitar el # para activarla): espera hasta 8 ms por frame a shaders nuevos
# para evitar tirones al manejar; puede bajar algo los FPS.
$env:LARP_PIPELINE_WAIT_MS = '8'
# (cambio en make.rs) Si un shader nuevo tarda en compilarse, durante hasta 5 s ese objeto no se dibuja
# en vez de congelar todo el juego 1-3 s. Lo que el juego necesita cuadro a cuadro nunca se salta.
# Para volver a congelar en vez de saltar, pon un # al inicio de esta linea y de la de arriba.
$env:LARP_PIPELINE_DROP_MS = '5000'
# Camara con mouse directa 1:1, como la de Darner (sin zona muerta ni suavizado; solo con mouse).
# Si se siente rara, pon un # al inicio de estas dos lineas.
$env:LARP_MOUSE_CAMERA = 'direct'
$env:LARP_MOUSE_CAMERA_SENS = '0.0015'
# Sin ray tracing (cambio en rt.rs): no se crean las estructuras de rayos de los objetos, ahorra VRAM y GPU.
# Las sombras/reflejos por rayos desaparecen. Para volver a tenerlo, pon un # al inicio.
$env:LARP_RT_OFF = '1'
# El driver de NVIDIA re-optimiza shaders en segundo plano y ocupa 6-10 nucleos (frames de 35 a 55-63 ms).
# Esto lo apaga. Para volver a como era, pon un # al inicio.
$env:LARP_DRIVER_BACKGROUND = 'off'
# Sin Modo de desarrollador Windows no deja apagarlo: entonces se encierra en los ultimos hilos de la CPU
# y el juego se queda con el resto (auto: solo con 6 nucleos o mas). Para quitarlo, pon un # al inicio.
$env:LARP_DRIVER_BACKGROUND_CPUS = 'auto'   # auto: lo elige bin\auto.ps1 segun este PC
# Bloques de texturas de 16 MB en vez de 64: se vacian y devuelven VRAM mas seguido (habia 1 GB libre sin usar).
# Para volver a 64, pon un # al inicio.
$env:LARP_TEX_HEAP_MB = '16'
# Texturas guardadas: botar solo lo justo para dejar espacio, el resto se reutiliza (menos lectura de disco y CPU). Para volver al original, pon un # al inicio.
$env:LARP_KEPT_TRIM = 'reserve'
# Nucleos: el hilo principal del juego y el que manda trabajo a la GPU tienen un nucleo fisico cada uno para ellos solos. 0 = apagado.
$env:LARP_MAIN_CORES = 'auto'   # auto: lo elige bin\auto.ps1 segun este PC
# Shaders de la lista: se pausan mientras el juego va a menos de ~28 fps (CPU al maximo); siguen en menus o cuando va holgado. 0 = apagado.
$env:LARP_PREWARM_IDLE_MS = '36'
# Carga de datos del juego: guarda en RAM lo ya descomprimido (medido: +1,2 fps en la ciudad). 0 = apagado.
# auto: 2 GB con 24 GB de RAM, 3 GB con 32 GB o mas, 1 GB con 16 GB, apagado con menos.
$env:LARP_DSTORAGE_RAM_MB = 'auto'
# Los hilos que cargan datos ceden la CPU a los del juego cuando todo esta ocupado. Para quitarlo, pon un # al inicio.
$env:LARP_DSTORAGE_PRIORITY = 'below'
# Shaders al iniciar (cambio en make.rs). background: entras sin esperar y los que faltan se preparan
# de a 2 mientras juegas, solo cuando el juego no esta pidiendo otros (no le quita CPU).
# off: solo cuando el juego los pide. hold: como venia, espera en el menu hasta tenerlos todos.
$env:LARP_PREWARM = 'background'
# precompilar-shaders.cmd (-Precompile): prepara TODOS los shaders con todos los nucleos y se cierra solo
# al terminar, sin entrar a jugar. Para dejarlo corriendo cuando no estas usando el PC.
if ($Precompile) {
    $env:LARP_PREWARM = 'hold'
    $env:LARP_PRELOAD = '1'
    $env:LARP_PRELOAD_THREADS = 'max'
    Remove-Item env:LARP_DRIVER_BACKGROUND_CPUS -ErrorAction SilentlyContinue
    Remove-Item env:LARP_MAIN_CORES -ErrorAction SilentlyContinue
}
# Pasada de memoria por frame (en la ciudad tomaba 15-30 ms en un solo hilo): la reparten hilos ayudantes.
# auto: los nucleos de tu CPU menos 2, hasta 6. 0 = como antes (un solo hilo).
$env:LARP_HEAP_PASS_THREADS = 'auto'
# Caches de busqueda del emulador (vienen apagadas). Medido en la prueba A/B de la 1.2.2, ciudad: 17,4 fps prendidas contra 16,3 apagadas.
# Para apagarlas, pon un # al inicio de las dos lineas.
$env:LARP_COPY_MEMO = '1'
$env:LARP_TEXTURE_AT_CACHE = '1'
# Candados de las vistas: con 6 ayudantes se esperaban entre ellos. Medido con esto: la espera bajo de 35 s a 3 s
# y los tirones de 8,7 a 4,4 por minuto.
# 1 = 1024 candados repartidos en vez de 64. Para volver, pon un # al inicio.
$env:LARP_DESCRIPTOR_STRIPES = '1'
# Ajuste automatico (bin\auto.ps1): los ajustes que dicen 'auto' se eligen segun la RAM, la VRAM
# y los nucleos de este PC. Un numero escrito a mano no se toca.
. (Join-Path $bin 'auto.ps1')
$opt['stream_budget'] = Set-LarpAuto $opt['stream_budget']
# --- fin ajustes laptop ---
# Optional: uncomment to enable MFGUnlocker (DLSS FG on RTX 30-series) or HDR10 output:
# $env:LARP_MFG_UNLOCKER = '1'
# $env:LARP_HDR = '1'

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
$log = Join-Path $logs 'play.log'
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
$args_ += '--'
if ($SkipIntro) { $args_ += '-skipToIIS' }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
Write-Host "options.ini: $($opt['frame_rate']) frames a second, stream budget $($opt['stream_budget'])"
Write-Host "log:  $log"
$exe = Join-Path $bin 'larp.exe'
$p = Start-Process -FilePath $exe -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
