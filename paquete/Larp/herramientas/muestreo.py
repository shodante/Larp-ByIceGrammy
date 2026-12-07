"""Muestreo de CPU simple para larp (Ice Grammy).

Cada pocos ms detiene un instante cada hilo de larp.exe que esta usando CPU,
anota en que instruccion esta (RIP) y lo suelta. Al final traduce las
direcciones a nombres de funcion con el .pdb de larp.exe (dbghelp) y escribe
un resumen: funciones mas calientes, por modulo y por hilo.

Uso:
  python muestreo.py grabar <salida.bin> [segundos] [proceso]   (espera a que el proceso exista)
  python muestreo.py resumen <salida.bin> [desde_s] [hasta_s]
"""
import ctypes as C
import ctypes.wintypes as W
import collections
import json
import os
import struct
import sys
import time

k32 = C.WinDLL("kernel32", use_last_error=True)
psapi = C.WinDLL("psapi", use_last_error=True)

TH32CS_SNAPTHREAD = 0x4
TH32CS_SNAPPROCESS = 0x2
PROCESS_QUERY_INFORMATION = 0x400
PROCESS_VM_READ = 0x10
THREAD_SUSPEND_RESUME = 0x2
THREAD_GET_CONTEXT = 0x8
THREAD_QUERY_INFORMATION = 0x40
THREAD_QUERY_LIMITED = 0x800
CONTEXT_CONTROL = 0x100001
CTX_SIZE = 1232
RIP_OFF = 0xF8


class THREADENTRY32(C.Structure):
    _fields_ = [("dwSize", W.DWORD), ("cntUsage", W.DWORD), ("th32ThreadID", W.DWORD),
                ("th32OwnerProcessID", W.DWORD), ("tpBasePri", W.LONG), ("tpDeltaPri", W.LONG),
                ("dwFlags", W.DWORD)]


class PROCESSENTRY32W(C.Structure):
    _fields_ = [("dwSize", W.DWORD), ("cntUsage", W.DWORD), ("th32ProcessID", W.DWORD),
                ("th32DefaultHeapID", C.c_size_t), ("th32ModuleID", W.DWORD), ("cntThreads", W.DWORD),
                ("th32ParentProcessID", W.DWORD), ("pcPriClassBase", W.LONG), ("dwFlags", W.DWORD),
                ("szExeFile", W.WCHAR * 260)]


class MODULEINFO(C.Structure):
    _fields_ = [("lpBaseOfDll", C.c_void_p), ("SizeOfImage", W.DWORD), ("EntryPoint", C.c_void_p)]


k32.CreateToolhelp32Snapshot.restype = W.HANDLE
k32.OpenProcess.restype = W.HANDLE
k32.OpenThread.restype = W.HANDLE
k32.SuspendThread.restype = W.DWORD
k32.SuspendThread.argtypes = [W.HANDLE]
k32.ResumeThread.argtypes = [W.HANDLE]
k32.GetThreadContext.argtypes = [W.HANDLE, C.c_void_p]
k32.QueryThreadCycleTime.argtypes = [W.HANDLE, C.POINTER(C.c_uint64)]
k32.CloseHandle.argtypes = [W.HANDLE]
k32.Thread32First.argtypes = k32.Thread32Next.argtypes = [W.HANDLE, C.POINTER(THREADENTRY32)]
k32.Process32FirstW.argtypes = k32.Process32NextW.argtypes = [W.HANDLE, C.POINTER(PROCESSENTRY32W)]
k32.GetThreadDescription.argtypes = [W.HANDLE, C.POINTER(C.c_wchar_p)]
k32.GetExitCodeProcess.argtypes = [W.HANDLE, C.POINTER(W.DWORD)]
psapi.EnumProcessModulesEx.argtypes = [W.HANDLE, C.POINTER(W.HMODULE), W.DWORD, C.POINTER(W.DWORD), W.DWORD]
psapi.GetModuleFileNameExW.argtypes = [W.HANDLE, W.HMODULE, W.LPWSTR, W.DWORD]
psapi.GetModuleInformation.argtypes = [W.HANDLE, W.HMODULE, C.POINTER(MODULEINFO), W.DWORD]


def find_pid(name):
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    e = PROCESSENTRY32W(); e.dwSize = C.sizeof(e)
    ok = k32.Process32FirstW(snap, C.byref(e)); pid = None
    while ok:
        if e.szExeFile.lower() == name.lower():
            pid = e.th32ProcessID
        ok = k32.Process32NextW(snap, C.byref(e))
    k32.CloseHandle(snap)
    return pid


def threads_of(pid):
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
    e = THREADENTRY32(); e.dwSize = C.sizeof(e); out = []
    ok = k32.Thread32First(snap, C.byref(e))
    while ok:
        if e.th32OwnerProcessID == pid:
            out.append(e.th32ThreadID)
        ok = k32.Thread32Next(snap, C.byref(e))
    k32.CloseHandle(snap)
    return out


def modules_of(hproc):
    arr = (W.HMODULE * 4096)(); need = W.DWORD()
    psapi.EnumProcessModulesEx(hproc, arr, C.sizeof(arr), C.byref(need), 3)
    mods = []
    for i in range(need.value // C.sizeof(W.HMODULE)):
        name = C.create_unicode_buffer(520)
        psapi.GetModuleFileNameExW(hproc, arr[i], name, 520)
        mi = MODULEINFO()
        psapi.GetModuleInformation(hproc, arr[i], C.byref(mi), C.sizeof(mi))
        mods.append((mi.lpBaseOfDll or 0, mi.SizeOfImage, name.value))
    return mods


def thread_name(h):
    p = C.c_wchar_p()
    if k32.GetThreadDescription(h, C.byref(p)) >= 0 and p.value:
        s = p.value
        k32.LocalFree(p)
        return s
    return ""


def record(out, seconds, proc, period=0.002):
    print(f"Esperando {proc}...", flush=True)
    while (pid := (int(proc) if proc.isdigit() else find_pid(proc))) is None:
        time.sleep(1)
    hproc = k32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid)
    print(f"{proc} pid {pid}: grabando {seconds} s", flush=True)
    raw = C.create_string_buffer(CTX_SIZE + 16)
    addr = (C.addressof(raw) + 15) & ~15
    ctx = (C.c_char * CTX_SIZE).from_address(addr)
    handles, last_cycles, names = {}, {}, {}
    samples = []
    t0 = time.perf_counter(); next_list = 0; mods = []
    while (now := time.perf_counter() - t0) < seconds:
        if now >= next_list:
            code = W.DWORD()
            if k32.GetExitCodeProcess(hproc, C.byref(code)) and code.value != 259:
                break
            for tid in threads_of(pid):
                if tid not in handles:
                    h = k32.OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, False, tid)
                    if h:
                        handles[tid] = h; names[tid] = thread_name(h); last_cycles[tid] = 0
            mods = modules_of(hproc) or mods
            next_list = now + 2.0
            # Side file with modules and thread names: if the window is closed
            # mid-write, `resumen` can still name the samples.
            try:
                with open(out + ".lado.json", "w") as f:
                    json.dump({"names": names, "modules": mods, "seconds": now}, f)
            except OSError:
                pass
        for tid, h in list(handles.items()):
            cyc = C.c_uint64()
            if not k32.QueryThreadCycleTime(h, C.byref(cyc)):
                k32.CloseHandle(h); del handles[tid]; continue
            busy = cyc.value - last_cycles[tid]
            last_cycles[tid] = cyc.value
            if busy < 200_000:  # used almost no CPU since the last look
                continue
            if k32.SuspendThread(h) == 0xFFFFFFFF:
                continue
            C.memset(addr, 0, CTX_SIZE)
            struct.pack_into("<I", ctx, 0x30, CONTEXT_CONTROL)
            if k32.GetThreadContext(h, addr):
                rip = struct.unpack_from("<Q", ctx, RIP_OFF)[0]
                samples.append((now, tid, rip, busy))
            k32.ResumeThread(h)
        time.sleep(period)
    for h in handles.values():
        k32.CloseHandle(h)
    with open(out, "w") as f:
        json.dump({"samples": samples, "names": names, "modules": mods, "seconds": now}, f)
    print(f"Listo: {len(samples)} muestras en {now:.0f} s -> {out}", flush=True)


def load(path):
    try:
        return json.load(open(path))
    except ValueError:
        # Cut short: keep the whole samples and take names and modules from
        # the side file.
        text = open(path).read()
        cut = text.rfind("], [")
        d = {"samples": json.loads(text[text.index("["):cut] + "]]")}
        d.update(json.load(open(path + ".lado.json")))
        d["seconds"] = d["samples"][-1][0] if d["samples"] else 0
        print(f"(archivo cortado: recuperadas {len(d['samples'])} muestras)")
        return d


def summarize(path, start=0.0, end=1e12):
    d = load(path)
    mods = sorted(d["modules"])
    dbg = C.WinDLL("dbghelp")
    dbg.SymInitializeW.argtypes = [W.HANDLE, W.LPCWSTR, W.BOOL]
    dbg.SymLoadModuleExW.restype = C.c_uint64
    dbg.SymLoadModuleExW.argtypes = [W.HANDLE, W.HANDLE, W.LPCWSTR, W.LPCWSTR, C.c_uint64, W.DWORD, C.c_void_p, W.DWORD]
    dbg.SymFromAddrW.argtypes = [W.HANDLE, C.c_uint64, C.POINTER(C.c_uint64), C.c_void_p]
    dbg.SymSetOptions(0x2 | 0x10)  # undecorate, no line numbers
    fake = W.HANDLE(0x1234)
    exe_dirs = ";".join(sorted({os.path.dirname(m[2]) for m in mods if m[2].lower().endswith("larp.exe")}))
    dbg.SymInitializeW(fake, exe_dirs or None, False)
    for base, size, name in mods:
        if name.lower().endswith("larp.exe"):
            dbg.SymLoadModuleExW(fake, None, name, None, base, size, None, 0)

    class SYMBOL_INFOW(C.Structure):
        _fields_ = [("SizeOfStruct", W.ULONG), ("TypeIndex", W.ULONG), ("Reserved", C.c_uint64 * 2),
                    ("Index", W.ULONG), ("Size", W.ULONG), ("ModBase", C.c_uint64), ("Flags", W.ULONG),
                    ("Value", C.c_uint64), ("Address", C.c_uint64), ("Register", W.ULONG), ("Scope", W.ULONG),
                    ("Tag", W.ULONG), ("NameLen", W.ULONG), ("MaxNameLen", W.ULONG), ("Name", W.WCHAR * 512)]

    import bisect
    bases = [m[0] for m in mods]
    cache = {}

    def where(rip):
        i = bisect.bisect_right(bases, rip) - 1
        if i >= 0 and rip < mods[i][0] + mods[i][1]:
            mod = os.path.basename(mods[i][2])
        else:
            mod = "?"
        if mod.lower() != "larp.exe":
            return mod, mod
        key = rip
        if key not in cache:
            s = SYMBOL_INFOW(); s.SizeOfStruct = 88; s.MaxNameLen = 512
            disp = C.c_uint64()
            cache[key] = s.Name if dbg.SymFromAddrW(fake, rip, C.byref(disp), C.byref(s)) else f"larp+{rip - mods[i][0]:#x}"
        return mod, cache[key]

    by_fn, by_mod, by_thread, by_thread_fn = (collections.Counter() for _ in range(4))
    n = 0
    for t, tid, rip, busy in d["samples"]:
        if not (start <= t <= end):
            continue
        n += 1
        mod, fn = where(rip)
        tn = d["names"].get(str(tid)) or str(tid)
        by_fn[fn] += 1; by_mod[mod] += 1; by_thread[tn.split(" ")[0] if tn[:1].isalpha() else tn] += 1
        by_thread_fn[(tn.split(" ")[0], fn)] += 1
    pct = lambda c: 100.0 * c / max(n, 1)
    print(f"{n} muestras entre {start:.0f} y {min(end, d['seconds']):.0f} s")
    print("\n== Por modulo")
    for k, c in by_mod.most_common(15): print(f"{pct(c):5.1f}%  {k}")
    print("\n== Por tipo de hilo")
    for k, c in by_thread.most_common(15): print(f"{pct(c):5.1f}%  {k}")
    print("\n== Funciones mas calientes")
    for k, c in by_fn.most_common(45): print(f"{pct(c):5.1f}%  {k[:150]}")
    print("\n== Funciones calientes en los hilos 'title'")
    tt = [(k[1], c) for k, c in by_thread_fn.items() if k[0] == "title"]
    tot = sum(c for _, c in tt)
    for k, c in sorted(tt, key=lambda x: -x[1])[:30]: print(f"{100.0 * c / max(tot, 1):5.1f}%  {k[:150]}")


if __name__ == "__main__":
    if sys.argv[1] == "grabar":
        record(sys.argv[2], float(sys.argv[3]) if len(sys.argv) > 3 else 120, sys.argv[4] if len(sys.argv) > 4 else "larp.exe")
    else:
        summarize(sys.argv[2], *(float(x) for x in sys.argv[3:5]))
