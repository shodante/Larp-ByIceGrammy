"""Monitor liviano mientras juegas: cada 5 s anota frecuencias, temperatura,
potencia y limites de la tarjeta y del procesador, uso de CPU y RAM libre.
No detiene ningun hilo del juego (a diferencia de muestreo.py).

  python monitor.py grabar <salida.csv> [proceso]   espera al proceso y se cierra cuando este termina
  python monitor.py resumen <entrada.csv>           promedios y cuanto tiempo estuvo limitado

Las razones de limite de la tarjeta (clocks_throttle_reasons) vienen como
bits: 0x1 nada que hacer (reposo), 0x4 limite de potencia por software,
0x8 frenado por calor de hardware, 0x20 limite de potencia por hardware,
0x40 frenado por calor por software, 0x80 por calor (hardware, de la placa)...
"""
import csv
import ctypes as C
import ctypes.wintypes as W
import os
import subprocess
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

POWRPROF = C.WinDLL("powrprof")
K32 = C.WinDLL("kernel32")


class PPI(C.Structure):
    _fields_ = [("Number", W.ULONG), ("MaxMhz", W.ULONG), ("CurrentMhz", W.ULONG),
                ("MhzLimit", W.ULONG), ("MaxIdleState", W.ULONG), ("CurrentIdleState", W.ULONG)]


class MEMSTAT(C.Structure):
    _fields_ = [("dwLength", W.DWORD), ("dwMemoryLoad", W.DWORD), ("ullTotalPhys", C.c_uint64),
                ("ullAvailPhys", C.c_uint64), ("ullTotalPageFile", C.c_uint64),
                ("ullAvailPageFile", C.c_uint64), ("ullTotalVirtual", C.c_uint64),
                ("ullAvailVirtual", C.c_uint64), ("ullAvailExtendedVirtual", C.c_uint64)]


class FT(C.Structure):
    _fields_ = [("lo", W.DWORD), ("hi", W.DWORD)]


PDH = C.WinDLL("pdh")
_pdh = {}


class PDHVAL(C.Structure):
    _fields_ = [("CStatus", W.DWORD), ("pad", W.DWORD), ("doubleValue", C.c_double)]


def perf_percent():
    """% Processor Performance (100 = frecuencia base; mas de 100 = turbo), de Windows."""
    if "q" not in _pdh:
        q = C.c_void_p(); c = C.c_void_p()
        PDH.PdhOpenQueryW(None, 0, C.byref(q))
        PDH.PdhAddEnglishCounterW(q, r"\Processor Information(_Total)\% Processor Performance", 0, C.byref(c))
        PDH.PdhCollectQueryData(q)
        _pdh["q"], _pdh["c"] = q, c
        return None
    PDH.PdhCollectQueryData(_pdh["q"])
    v = PDHVAL(); t = W.DWORD()
    if PDH.PdhGetFormattedCounterValue(_pdh["c"], 0x200, C.byref(t), C.byref(v)) == 0:
        return v.doubleValue
    return None


def cpu_mhz():
    n = os.cpu_count() or 16
    arr = (PPI * n)()
    POWRPROF.CallNtPowerInformation(11, None, 0, arr, C.sizeof(arr))
    base = max(a.MaxMhz for a in arr)
    pct = perf_percent()
    real = base * pct / 100.0 if pct else 0
    return real, base, min(a.MhzLimit for a in arr)


def system_times():
    idle, kern, user = FT(), FT(), FT()
    K32.GetSystemTimes(C.byref(idle), C.byref(kern), C.byref(user))
    v = lambda t: t.hi << 32 | t.lo
    return v(idle), v(kern) + v(user)  # kernel time includes idle


def ram_free_mb():
    m = MEMSTAT(); m.dwLength = C.sizeof(m)
    K32.GlobalMemoryStatusEx(C.byref(m))
    return m.ullAvailPhys // 2**20


GPU_FIELDS = "clocks.sm,clocks.max.sm,clocks.mem,temperature.gpu,power.draw,utilization.gpu,memory.used,memory.total,clocks_throttle_reasons.active"


def gpu_reader(latest):
    try:
        p = subprocess.Popen(["nvidia-smi", f"--query-gpu={GPU_FIELDS}", "--format=csv,noheader,nounits", "-lms", "5000"],
                             stdout=subprocess.PIPE, text=True, creationflags=0x08000000)
    except OSError:
        return
    for line in p.stdout:
        latest["gpu"] = [x.strip() for x in line.split(",")]


def record(out, proc):
    from muestreo import find_pid
    print(f"Esperando {proc}...", flush=True)
    while find_pid(proc) is None:
        time.sleep(1)
    print("Monitoreando; se cierra solo cuando termine el juego.", flush=True)
    perf_percent()
    latest = {}
    threading.Thread(target=gpu_reader, args=(latest,), daemon=True).start()
    head = ["segundos", "cpu_mhz_real", "cpu_mhz_base", "cpu_mhz_limite_min", "cpu_uso_pct", "ram_libre_mb",
            "gpu_mhz", "gpu_mhz_max", "gpu_mem_mhz", "gpu_temp_c", "gpu_watts", "gpu_uso_pct", "vram_usada_mb",
            "vram_total_mb", "gpu_limites_hex"]
    t0 = time.time()
    idle0, busy0 = system_times()
    with open(out, "w", newline="") as f:
        w = csv.writer(f); w.writerow(head); f.flush()
        while find_pid(proc) is not None:
            time.sleep(5)
            idle1, busy1 = system_times()
            total = busy1 - busy0
            use = 100.0 * (1 - (idle1 - idle0) / total) if total else 0.0
            idle0, busy0 = idle1, busy1
            avg, top, floor = cpu_mhz()
            g = latest.get("gpu") or [""] * 9
            w.writerow([round(time.time() - t0), round(avg), top, floor, round(use, 1), ram_free_mb(), *g])
            f.flush()
    print("Listo.", flush=True)


def summarize(path):
    rows = list(csv.DictReader(open(path)))
    rows = [r for r in rows if r["gpu_mhz"]]
    if not rows:
        print("sin datos")
        return
    f = lambda k: [float(r[k]) for r in rows]
    avg = lambda v: sum(v) / len(v)
    print(f"{len(rows)} lecturas ({rows[-1]['segundos']} s)")
    print(f"CPU: {avg(f('cpu_mhz_real')):.0f} MHz reales promedio (min {min(f('cpu_mhz_real')):.0f}, max {max(f('cpu_mhz_real')):.0f}; base {rows[0]['cpu_mhz_base']}); uso {avg(f('cpu_uso_pct')):.0f}%")
    print(f"GPU: {avg(f('gpu_mhz')):.0f} MHz promedio de un maximo de {max(f('gpu_mhz_max')):.0f} (min {min(f('gpu_mhz')):.0f}); "
          f"uso {avg(f('gpu_uso_pct')):.0f}%; {avg(f('gpu_watts')):.0f} W; {avg(f('gpu_temp_c')):.0f} C (max {max(f('gpu_temp_c')):.0f})")
    print(f"VRAM: {avg(f('vram_usada_mb')):.0f} MB promedio, max {max(f('vram_usada_mb')):.0f} de {rows[0]['vram_total_mb']}")
    print(f"RAM libre: min {min(f('ram_libre_mb')):.0f} MB")
    reasons = {}
    for r in rows:
        try:
            v = int(r["gpu_limites_hex"], 16)
        except ValueError:
            continue
        for bit, name in ((0x4, "limite de potencia (software)"), (0x8, "freno por calor"), (0x20, "limite de potencia (hardware)"),
                          (0x40, "calor (software)"), (0x80, "calor (placa)"), (0x100, "limite de potencia de la placa")):
            if v & bit:
                reasons[name] = reasons.get(name, 0) + 1
    if reasons:
        print("La tarjeta estuvo limitada por:", ", ".join(f"{k} {100 * n / len(rows):.0f}% del tiempo" for k, n in reasons.items()))
    else:
        print("La tarjeta no estuvo limitada por potencia ni calor.")


if __name__ == "__main__":
    if sys.argv[1] == "grabar":
        record(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "larp.exe")
    else:
        summarize(sys.argv[2])
