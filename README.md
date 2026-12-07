# larp mejorado — mejoras de Ice Grammy

Emulador larp optimizado para laptops gamer
(probado en Ryzen 7 7435HS + RTX 4050 6 GB + 24 GB de RAM).

## ⬇️ Descargar e instalar

Todo viene en un solo zip: no hace falta descargar nada más. Necesitas el juego y una tarjeta **NVIDIA**.

| Versión | Descarga directa |
|---|---|
| **1.2.3** (la recomendada) | [larp-mejorado-v1.2.3-IceGrammy-completo.zip](https://github.com/shodante/Larp-ByIceGrammy/raw/main/descargas/larp-mejorado-v1.2.3-IceGrammy-completo.zip) |
| **1.2.0** | [larp-mejorado-v1.2.0-IceGrammy-completo.zip](https://github.com/shodante/Larp-ByIceGrammy/raw/main/descargas/larp-mejorado-v1.2.0-IceGrammy-completo.zip) |

1. **Descarga** el zip de tu versión (links de arriba). Si GitHub abre la página del archivo, aprieta el botón de descarga (↓) arriba a la derecha.
2. **Descomprímelo** donde quieras (clic derecho → Extraer todo). Queda una carpeta `Larp`.
3. Abre `Larp` y corre **`configure.cmd`**: te pide la carpeta del juego (la que tiene `game_scarlett_master.exe`).
4. **Opcional, recomendado:** corre `precompilar-shaders.cmd` una vez y espera a que se cierre solo. Así no hay tirones de shaders al empezar.
5. **Juega** con **`series-s.cmd`**.

¿Ya tenías otro larp? Descomprime el nuestro en una carpeta nueva. Para seguir con tus partidas guardadas, copia la carpeta `data` de tu larp viejo dentro de la carpeta `Larp` nueva.

Los otros `.cmd` son para medir (necesitan [Python 3](https://www.python.org/downloads/)): `jugar-liviano.cmd` juega y graba el monitor, y `analizar.cmd` hace el informe después.
Más abajo, en **Herramientas de medición**, está el detalle.

> **Mejoras hechas por Ice Grammy.** Cada una se midió jugando en la ciudad (la zona más pesada) antes de dejarla:
>
> | Mejora nuestra | Resultado medido |
> |---|---|
> | Caché en RAM de los datos del juego ya descomprimidos | 18,0 → 19,9 fps |
> | Cachés de búsqueda del emulador prendidas (1.2.3) | 16,3 → 17,4 fps |
> | Reverb del audio con FFT de mitad de tamaño y AVX2 | 51 → 19 µs por bloque |
> | Driver de NVIDIA sin re-optimizar en segundo plano | frames de 55–63 ms vuelven a ~35 ms |
> | Shaders lentos: se salta el objeto en vez de congelar | sin congelones de 1–3 s |
>
> Además: registro de tirones con su causa, herramientas para medir cada partida y ajustes en español para laptops de 6 GB de VRAM.

El código de nuestras mejoras está en los commits que empiezan con "Ice Grammy's laptop".

## Versiones

| Rama | Base | Para quién |
|---|---|---|
| `main` | larp **1.2.3** | La recomendada: la más rápida y con menos tirones. |
| `v1.2.0` | larp **1.2.0** | La versión en la que más trabajamos; queda por si la 1.2.3 te da problemas. |

## Mejoras que hicimos nosotros (detalle)

**Carga de datos del juego**
- Caché en RAM de los datos del juego ya descomprimidos (`LARP_DSTORAGE_RAM_MB`): no se vuelven a leer ni descomprimir. Medido: **18,0 → 19,9 fps** (mediana).
- Los hilos que cargan datos ceden la CPU al juego cuando todo está ocupado (`LARP_DSTORAGE_PRIORITY=below`).

**Tirones de shaders**
- Si un shader nuevo tarda en compilarse, ese objeto no se dibuja por un momento (hasta `LARP_PIPELINE_DROP_MS`) en vez de congelar todo el juego 1–3 s.
- Los shaders que faltan se preparan en segundo plano solo cuando sobra CPU (`LARP_PREWARM=background`, `LARP_PREWARM_IDLE_MS`).
- `precompilar-shaders.cmd` los deja todos listos antes de jugar.

**CPU**
- El hilo principal del juego y el que le manda trabajo a la GPU tienen un núcleo físico cada uno (`LARP_MAIN_CORES`).
- El driver de NVIDIA no re-optimiza shaders en segundo plano (`LARP_DRIVER_BACKGROUND=off`); antes ocupaba 6–10 núcleos y subía los frames de 35 a 55–63 ms.
- Pasada de memoria por frame repartida en hilos ayudantes (`LARP_HEAP_PASS_THREADS`); en la ciudad tomaba 15–30 ms en un solo hilo.
- Audio: reverb con FFT de mitad de tamaño y AVX2, **51 → 19 µs** por bloque con la misma salida (test `bench_convolution`).

**VRAM (tarjetas de 6 GB)**
- Ray tracing apagado (`LARP_RT_OFF`): ahorra VRAM y GPU.
- Bloques de texturas de 16 MB en vez de 64 (`LARP_TEX_HEAP_MB`): se devuelve VRAM más seguido.
- Texturas guardadas: se bota solo lo justo para hacer espacio (`LARP_KEPT_TRIM=reserve`).

**Solo en la 1.2.3**
- Cachés de búsqueda del emulador prendidas (`LARP_COPY_MEMO`, `LARP_TEXTURE_AT_CACHE`, que venían apagadas). Medido en la misma partida, alternando cada 30 s: **16,3 → 17,4 fps**.
- 6 hilos ayudantes en la pasada de memoria y `stream_budget = 3000`.

**Comodidad**
- Menús en español, ventana sin bordes, mouse y teclado sin esperar un control, cámara con mouse directa 1:1.
- El límite de fps (30/40/60) se elige en el menú del juego (F10 → Imagen) en vez de quedar fijo.

**Mediciones (para ver qué falla en tu PC)**
- Registro de tirones: cada frame mucho más largo de lo normal queda anotado con su causa (líneas `hitch:` en el log).
- `LARP_FRAME_CHAIN` (1.2.3): cada 5 s dice en qué se va el frame del juego. Casi no gasta.
- Pruebas A/B dentro de una misma partida (`LARP_HEAP_PASS_AB`; en la 1.2.3 también `LARP_CACHES_AB`).

## Ajusta según tu PC

Todo está en `Larp\bin\launch.ps1`, con un comentario en español en cada línea. Para desactivar un ajuste, pon `#` al inicio de su línea.

| Tu PC | Cambia |
|---|---|
| 16 GB de RAM | `LARP_DSTORAGE_RAM_MB` a `1536` (con 24 GB usamos 3072). |
| 8 GB de VRAM o más | `stream_budget = default` en `options.ini`. |
| CPU de 6 núcleos | `LARP_HEAP_PASS_THREADS` a `3`. |
| Quieres ray tracing | Pon `#` en la línea de `LARP_RT_OFF`. |

## Herramientas de medición

Necesitan [Python 3](https://www.python.org/downloads/) (marca "Add to PATH" al instalarlo). El monitor necesita una tarjeta NVIDIA.

- `jugar-liviano.cmd`: juega y graba cada 5 s CPU, RAM libre, GPU, temperatura y VRAM en `logs\monitor.csv`.
- `analizar.cmd`: al cerrar el juego, arma el informe de la partida en `logs\informe.txt`: fps en las zonas pesadas, tirones con su causa y los 12 peores, VRAM, RAM y temperaturas.
- `jugar-y-medir.cmd`: además mide en qué funciones gasta CPU el emulador. Es pesado y puede meter tirones; úsalo solo para pruebas.

## Compilar

```
cargo build --release -p larp
cargo test --release -p larp-gpu -p larp-hle
```

Los cambios de código están en los commits que empiezan con "Ice Grammy's laptop".
No incluye archivos del juego, partidas guardadas ni cachés.
