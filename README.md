# larp mejorado — mejoras de Ice Grammy

Emulador larp optimizado para laptops gamer
(probado en Ryzen 7 7435HS + RTX 4050 6 GB + 24 GB de RAM).

## ⬇️ Descargar e instalar

Todo viene en un solo zip: no hace falta descargar nada más. Necesitas el juego y una tarjeta **NVIDIA**.

| Versión | Descarga directa |
|---|---|
| **1.2.4** (la recomendada) | [![Descargar 1.2.4](https://img.shields.io/badge/%E2%AC%87%20Descargar-1.2.4-2ea44f?style=for-the-badge)](https://github.com/shodante/Larp-ByIceGrammy/raw/main/descargas/larp-mejorado-v1.2.4-IceGrammy-completo.zip)<br><sub>zip completo, 78 MB</sub> |
| **1.2.3** | [![Descargar 1.2.3](https://img.shields.io/badge/%E2%AC%87%20Descargar-1.2.3-0969da?style=for-the-badge)](https://github.com/shodante/Larp-ByIceGrammy/raw/main/descargas/larp-mejorado-v1.2.3-IceGrammy-completo.zip)<br><sub>zip completo, 75 MB</sub> |
| **1.2.0** | [![Descargar 1.2.0](https://img.shields.io/badge/%E2%AC%87%20Descargar-1.2.0-6e7781?style=for-the-badge)](https://github.com/shodante/Larp-ByIceGrammy/raw/main/descargas/larp-mejorado-v1.2.0-IceGrammy-completo.zip)<br><sub>zip completo, 75 MB</sub> |

**La primera vez:**

1. **Descarga** el zip de tu versión: aprieta el botón de arriba y se baja solo. El verde (1.2.4) es el recomendado.
2. **Extráelo** donde quieras (clic derecho → Extraer todo). Queda una carpeta `Larp`.
3. Abre `Larp` y corre **`configure.cmd`**: te pide la carpeta del juego (la que tiene `game_scarlett_master.exe`).
   Es obligatorio: sin este paso, `series-s.cmd` se cierra con el aviso "run configure.cmd first".
4. **Opcional, recomendado:** corre **`precompilar-shaders.cmd`** y espera a que se cierre solo.
   Si te lo saltas, la primera partida tiene tirones mientras se arman los shaders.
5. **Juega** con **`series-s.cmd`**.

**Las siguientes veces:** solo `series-s.cmd`.

**¿Juegas con control?** Viene en `auto`: si el control está conectado al abrir el juego, salen sus íconos (Xbox o PlayStation); si no, los del teclado. Para elegirlo fijo, en `Larp\options.ini` cambia `controles = auto` por `controles = mando` o `controles = teclado`.

¿Ya tenías otro larp? Descomprime el nuestro en una carpeta nueva. Para seguir con tus partidas guardadas, copia la carpeta `data` de tu larp viejo dentro de la carpeta `Larp` nueva.

> **Mejoras hechas por Ice Grammy.** Cada una se midió jugando en la ciudad (la zona más pesada) antes de dejarla:
>
> | Mejora nuestra | Resultado medido |
> |---|---|
> | Caché en RAM de los datos del juego ya descomprimidos | 18,0 → 19,9 fps |
> | Cachés de búsqueda del emulador prendidas (1.2.3) | 16,3 → 17,4 fps |
> | Reverb del audio con FFT de mitad de tamaño y AVX2 | 51 → 19 µs por bloque |
> | Driver de NVIDIA sin re-optimizar en segundo plano | frames de 55–63 ms vuelven a ~35 ms |
> | Shaders lentos: se salta el objeto en vez de congelar | sin congelones de 1–3 s |
> | Candados de las vistas repartidos (1.2.4) | tirones 8,7 → 4,4 por minuto; espera de candados 35 s → 3 s |
>
> Además: ajustes en español, y en la 1.2.4 se ajustan solos según la RAM, la tarjeta y los núcleos de tu PC.

El código de nuestras mejoras está en los commits que empiezan con "Ice Grammy's laptop".

## Versiones

| Rama | Base | Para quién |
|---|---|---|
| `main` | larp **1.2.4** | La recomendada: la mitad de tirones que la 1.2.3 y se ajusta sola a tu PC. |
| `v1.2.4` | larp **1.2.4** | El mismo código de `main`, con cada cambio en su commit. |
| `v1.2.3` | larp **1.2.3** | La anterior; queda por si la 1.2.4 te da problemas. |
| `v1.2.0` | larp **1.2.0** | La versión en la que más trabajamos; queda por si las otras te dan problemas. |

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

**Solo en la 1.2.4**
- Candados de las vistas repartidos (`LARP_DESCRIPTOR_STRIPES=1`): con 6 hilos ayudantes se esperaban entre ellos. Medido contra la 1.2.3: **8,7 → 4,4 tirones por minuto**, la espera de candados **35 s → 3 s**, el peor tirón 3,5 → 1,2–2,6 s, con los mismos fps.
- Ajuste automático (`bin\auto.ps1`): los ajustes que dicen `auto` se eligen según tu PC al abrir el juego (caché en RAM, hilos ayudantes, núcleos reservados y `stream_budget`).
- Pruebas medidas que quedaron así: caché en RAM prendida (**+1,2 fps**), shaders en segundo plano con pausa cuando el juego va lento (**3,7–4,1 contra 4,9–5,4 tirones por minuto**).

**Comodidad**
- Menús en español, ventana sin bordes, controles a elección (`controles` en options.ini: auto, teclado o mando), cámara con mouse directa 1:1.
- El límite de fps (30/40/60) se elige en el menú del juego (F10 → Imagen) en vez de quedar fijo.

## Ajusta según tu PC

En la **1.2.4** no hace falta tocar nada: al abrir el juego, la ventana dice qué eligió ("ajuste automatico: ..."). Si quieres otro valor, escribe el número en vez de `auto`.

Todo está en `Larp\bin\launch.ps1`, con un comentario en español en cada línea. Para desactivar un ajuste, pon `#` al inicio de su línea.
En la 1.2.3 y la 1.2.0:

| Tu PC | Cambia |
|---|---|
| 16 GB de RAM | `LARP_DSTORAGE_RAM_MB` a `1024` (con 24 GB, 2048). |
| 8 GB de VRAM o más | `stream_budget = default` en `options.ini`. |
| CPU de 6 núcleos | `LARP_HEAP_PASS_THREADS` a `3`. |
| Quieres ray tracing | Pon `#` en la línea de `LARP_RT_OFF`. |

## Compilar

```
cargo build --release -p larp
cargo test --release -p larp-gpu -p larp-hle
```

Los cambios de código están en los commits que empiezan con "Ice Grammy's laptop".
No incluye archivos del juego, partidas guardadas ni cachés.
