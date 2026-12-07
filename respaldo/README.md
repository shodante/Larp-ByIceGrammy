# larp mejorado (Ice Grammy)

Fork de [larp](https://github.com/gamingwithhomie/larp) con parches para una laptop Ryzen 7 7435HS + RTX 4050 6 GB + 24 GB RAM.
Cada rama `pub/vX.Y.Z` es la versión oficial `vX.Y.Z` con nuestros parches encima (commits "Ice Grammy's laptop: ...").
La más nueva es `pub/v1.2.3`.

## Parches principales

- **Caché en RAM de los datos del juego ya descomprimidos** (`LARP_DSTORAGE_RAM_MB`) con hilos de carga en baja prioridad (`LARP_DSTORAGE_PRIORITY=below`). Medido: fps mediana 18,0 → 19,9.
- **Reverb del audio** con FFT de mitad de tamaño y AVX2: 51 → ~19 µs por bloque, misma salida (test `bench_convolution`).
- **Pasada de memoria** (vistas de buffers del heap) repartida en hilos ayudantes (`LARP_HEAP_PASS_THREADS`).
- **Shaders**: si uno tarda, ese objeto no se dibuja hasta `LARP_PIPELINE_DROP_MS` en vez de congelar el juego; precarga en segundo plano solo con CPU libre (`LARP_PREWARM=background`, `LARP_PREWARM_IDLE_MS`).
- **CPU**: núcleo propio para el hilo principal del juego y el de envío (`LARP_MAIN_CORES`); driver de NVIDIA sin reoptimizar en segundo plano (`LARP_DRIVER_BACKGROUND=off`).
- **VRAM**: ray tracing apagado (`LARP_RT_OFF`), bloques de texturas de 16 MB (`LARP_TEX_HEAP_MB`), recorte de texturas guardadas (`LARP_KEPT_TRIM=reserve`).
- **Mediciones**:
  - registro de tirones (líneas `hitch:`) con su causa;
  - cadena del frame del juego y etapas de cada envío (`LARP_FRAME_CHAIN`);
  - prueba A/B dentro de una partida (`LARP_CACHES_AB`, `LARP_HEAP_PASS_AB`).

## Carpetas

- `respaldo/carpeta-juego/`: `launch.ps1` (va en `Larp\bin\`), `options.ini` y lanzadores `.cmd` (van en `Larp\`).
  - `jugar-liviano.cmd`: juega y graba el monitor.
  - `analizar.cmd`: informe completo de la última partida.
- `respaldo/herramientas/`: `analizar.py`, `monitor.py`, `tirones.py` y `muestreo.py` (Python 3, Windows). Van en una carpeta `herramientas` dos niveles arriba de `Larp\`.
- `respaldo/diffs/`: los parches de cada versión como diff.

## Compilar

```
cargo build --release -p larp
cargo test --release -p larp-gpu -p larp-hle
```

No incluye archivos del juego ni partidas guardadas.
