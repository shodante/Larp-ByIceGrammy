r"""Informe completo de una partida, en un solo comando (Ice Grammy).

  python analizar.py <carpeta Larp>        por ejemplo: python analizar.py ..\Larp

Lee logs\play.log y logs\monitor.csv y dice:
  1. fps en zonas pesadas (mas de 3000 dibujos) con las caches ON y OFF (prueba A/B).
  2. tirones por tipo y, en los de pasada de memoria, que parte de la pasada tardo.
  3. donde se va el frame del juego (LARP_FRAME_CHAIN): sus Sleep y sus llamadas.
  4. VRAM: uso contra el presupuesto de Windows y memoria compartida.
  5. cache de RAM de dstorage, y el resumen del monitor (temperaturas, limites, RAM libre).
"""
import os
import re
import statistics
import sys
from collections import Counter, defaultdict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import monitor  # noqa: E402
import tirones  # noqa: E402

ESC = re.compile(r"\x1b\[[0-9;]*m")
FPS = re.compile(r"INFO larp_gpu::host: ([\d.]+) fps, ([\d.]+) ms/frame .*?, (\d+) draws/frame")
MODES = re.compile(r"helpers (ON|OFF|always)(?:; caches (ON|OFF|default))?")
PARTS = re.compile(r"heap pass parts: finding (\d+) ms, looking (\d+) ms, spans (\d+) ms, refreshing (\d+) ms, (\d+) full passes, (\d+) views(?: \(inside the looks: host slots (\d+) ms, finding copies (\d+) ms(?:; lock waits (\d+) ms in (\d+))?\))?")
VRAM = re.compile(r"the card's own memory in use (\d+) of a budget of (\d+), the PC's shared with the card in use (\d+)")
RAMC = re.compile(r"dstorage RAM cache: over 30 s (\d+) hits .*?(\d+)% hits")


def lines(path):
    for line in open(path, encoding="utf-8", errors="replace"):
        yield ESC.sub("", line.rstrip("\n"))


def mid(v):
    return statistics.median(v) if v else float("nan")


def main(folder):
    # El emulador escribe sus lineas en play.log o en play.log.err segun la version: el mas grande.
    logs = [os.path.join(folder, "logs", n) for n in ("play.log", "play.log.err")]
    log = max((p for p in logs if os.path.exists(p)), key=os.path.getsize)
    print(f"== Partida: {log}\n")
    caches = "default"
    fps = defaultdict(list)
    parts = []
    chain = []
    heavy = False
    vram = []
    ramc = []
    for line in lines(log):
        m = MODES.search(line)
        if m and "heap pass parts per frame" in line:
            caches = m.group(2) or "default"
            continue
        m = FPS.search(line)
        if m:
            heavy = int(m.group(3)) > 6000
        if m and int(m.group(3)) > 3000:
            fps[caches].append(float(m.group(1)))
        m = PARTS.search(line)
        if m and "hitch:" in line:
            parts.append([int(x or 0) for x in m.groups()])
        if heavy and ("(LARP_CARD_TIMES)" in line or "submission parts (LARP_FRAME_CHAIN)" in line):
            chain.append(line.split("INFO", 1)[-1])
        m = VRAM.search(line)
        if m:
            vram.append([int(x) for x in m.groups()])
        m = RAMC.search(line)
        if m:
            ramc.append(int(m.group(2)))

    print("1) fps en zonas pesadas (ventanas de 5 s con mas de 3000 dibujos)")
    for k in ("ON", "OFF", "default"):
        if fps[k]:
            print(f"   caches {k:7}: {len(fps[k]):3} ventanas, mediana {mid(fps[k]):.1f} fps, promedio {sum(fps[k]) / len(fps[k]):.1f}")
    if fps["ON"] and fps["OFF"]:
        d = mid(fps["ON"]) - mid(fps["OFF"])
        print(f"   diferencia ON - OFF: {d:+.1f} fps (menos de 0.5 es ruido)")

    print("\n2) tirones")
    tirones.main(log)
    if parts:
        tot = [sum(p[i] for p in parts) for i in range(10)]
        print(f"\n   En los {len(parts)} tirones, la pasada de memoria se repartio asi (ms sumados): "
              f"buscar {tot[0]}, mirar {tot[1]}, tramos {tot[2]}, refrescar {tot[3]}; pasadas completas {tot[4]}, vistas {tot[5]}"
              f"; dentro de mirar (hilos sumados): crear vistas {tot[6]}, buscar copias {tot[7]}, esperando candados {tot[8]} ms en {tot[9]} esperas")
        big = sorted(parts, key=lambda p: -sum(p[:4]))[:5]
        for p in big:
            print(f"   peor: buscar {p[0]}, mirar {p[1]}, tramos {p[2]}, refrescar {p[3]} ms; completas {p[4]}; vistas {p[5]}; crear vistas {p[6]}, buscar copias {p[7]}, candados {p[8]} ms")

    print("\n3) donde se va el frame del juego en zonas muy pesadas (mas de 6000 dibujos; ultimas lineas)")
    if chain:
        for c in chain[-4:]:
            print("   " + c[:1500])
    else:
        print("   sin datos (LARP_FRAME_CHAIN no estaba puesto)")

    print("\n4) VRAM (MB)")
    if vram:
        over = [u - b for u, b, s in vram]
        print(f"   {len(vram)} lecturas: uso mediana {mid([v[0] for v in vram]):.0f} de presupuesto {mid([v[1] for v in vram]):.0f}; "
              f"sobre el presupuesto en {sum(o > 0 for o in over)} (peor {max(over)}); compartida con la PC mediana {mid([v[2] for v in vram]):.0f}, max {max(v[2] for v in vram)}")

    print("\n5) cache de RAM de dstorage y monitor")
    if ramc:
        print(f"   aciertos de la cache: mediana {mid(ramc):.0f}% en {len(ramc)} lecturas")
    csv_path = os.path.join(folder, "logs", "monitor.csv")
    if os.path.exists(csv_path):
        monitor.summarize(csv_path)


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else ".")
