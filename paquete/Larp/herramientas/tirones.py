"""Lee las lineas "hitch:" del log del emulador y dice de que tipo fue cada tirón.

  python tirones.py <play.log.err> [desde_hh:mm:ss] [hasta_hh:mm:ss]

Tipos (por lo que el proceso hizo durante el frame largo):
  CPU ocupada      usó 4 o más núcleos: trabajo real (pasada de memoria, dibujos...).
  espera tarjeta   esperó a la GPU más de la mitad del frame.
  disco            leyó más de 20 MB del disco.
  carga de archivos los hilos que leen/descomprimen datos del juego usaron más de 60 ms en el frame.
  fallos memoria   más de 20.000 fallos de página: Windows moviendo memoria.
  pasada memoria   la pasada de vistas de buffers usó más de 15 ms.
  espera           el proceso casi no usó CPU (menos de 1,5 núcleos): estaba bloqueado
                   esperando algo (un candado, un shader, el sistema).
"""
import re
import sys
from collections import Counter

LINE = re.compile(
    r"^(\S+Z)\s+INFO larp_gpu::hitch: hitch: frame took (\d+) ms \(usual (\d+)\); the process used (\d+) ms of processor "
    r"\(([\d.]+) cores; (\d+) ms of it in the system\), (\d+) page faults, ([\d.]+) MB read from disk, file workers busy (\d+) ms; "
    r"submitting thread: preparing (\d+) ms, waiting for the card (\d+) ms; heap pass (\d+) ms; (\d+) draws")
ESC = re.compile(r"\x1b\[[0-9;]*m")


def kind(wall, cores, kernel, faults, mb, files, prep, wait, heap):
    k = []
    if files >= 60:
        k.append("carga de archivos")
    if heap >= 15:
        k.append("pasada memoria")
    if mb >= 20:
        k.append("disco")
    if faults >= 20000:
        k.append("fallos memoria")
    if wait >= wall / 2:
        k.append("espera tarjeta")
    if cores >= 4:
        k.append("CPU ocupada")
    if cores < 1.5:
        k.append("espera")
    return k or ["mixto"]


MODE = re.compile(r"heap pass parts per frame: .*helpers (ON|OFF|always)")


def main(path, start=None, end=None):
    rows = []
    mode = "always"
    seconds = Counter()
    per_mode = Counter()
    for line in open(path, encoding="utf-8", errors="replace"):
        line = ESC.sub("", line.strip())
        mm = MODE.search(line)
        if mm:
            mode = mm.group(1)
            if (not start or line[11:19] >= start) and (not end or line[11:19] <= end):
                seconds[mode] += 5
            continue
        m = LINE.match(line)
        if not m:
            continue
        t = m.group(1)[11:19]
        if start and t < start or end and t > end:
            continue
        vals = [float(x) for x in m.groups()[1:]]
        rows.append((t, *vals))
        per_mode[mode] += 1
    if not rows:
        print("no hay lineas 'hitch:' (el exe es de antes del grabador, o no hubo tirones)")
        return
    print(f"{len(rows)} tirones registrados (los que el emulador dejó pasar por el límite de 15 cada 10 s no están)")
    walls = sorted(r[1] for r in rows)
    print(f"duración: mediana {walls[len(walls) // 2]:.0f} ms, peor {walls[-1]:.0f} ms")
    count = Counter()
    lost = Counter()
    for t, wall, usual, cpu, cores, kern, faults, mb, files, prep, wait, heap, draws in rows:
        for k in kind(wall, cores, kern, faults, mb, files, prep, wait, heap):
            count[k] += 1
            lost[k] += wall - usual
    print("\nTipo                 tirones   ms perdidos")
    for k, n in count.most_common():
        print(f"{k:20} {n:7}   {lost[k]:8.0f}")
    print("\nLos 12 peores:")
    print("hora      ms  nucleos  fallos  MB_disco  hilos_archivos  espera_tarjeta  pasada  dibujos  tipo")
    for r in sorted(rows, key=lambda r: -r[1])[:12]:
        t, wall, usual, cpu, cores, kern, faults, mb, files, prep, wait, heap, draws = r
        print(f"{t}  {wall:4.0f}  {cores:6.1f}  {faults:6.0f}  {mb:8.1f}  {files:14.0f}  {wait:14.0f}  {heap:6.0f}  {draws:7.0f}  {'+'.join(kind(wall, cores, kern, faults, mb, files, prep, wait, heap))}")


if __name__ == "__main__":
    main(sys.argv[1], *(sys.argv[2:4]))
