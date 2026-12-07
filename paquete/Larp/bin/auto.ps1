# Ajuste automatico segun el PC (Ice Grammy). Lo usa launch.ps1.
#
# Mira la RAM, la memoria de la tarjeta (VRAM) y los nucleos de la CPU, y elige los valores
# de los ajustes que en launch.ps1 u options.ini dicen 'auto'. Un ajuste con un numero
# escrito a mano no se toca.
#
# Las reglas salen de lo medido en una laptop Ryzen 7 7435HS + RTX 4050 6 GB + 24 GB:
# - Cache de carga en RAM: 4 GB dio +1,9 fps, pero la RAM libre bajo a ~200 MB y aparecieron
#   tirones de 2-3 s (Windows moviendo memoria); con 3 GB la RAM libre bajo a 205 MB y hubo un
#   tiron de 3,5 s. Con 2 GB: +1,2 fps y nunca menos de 330 MB libres. Por eso ~1/12 de la RAM.
# - Presupuesto de texturas: con 6 GB de VRAM, 3000 MB. Con 8 GB o mas, el del juego.
# - Hilos ayudantes de la pasada de memoria: los nucleos fisicos menos 2 (uno para el hilo
#   principal del juego y otro para el que manda trabajo a la GPU), hasta 6.
# - Nucleos reservados y nucleos del driver: solo con 6 nucleos fisicos o mas; con menos,
#   reservar nucleos le quita CPU al resto del juego.

function Get-LarpPc {
    $cs = Get-CimInstance Win32_ComputerSystem
    $cpu = @(Get-CimInstance Win32_Processor)
    $vram = 0
    $key = 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*'
    foreach ($a in @(Get-ItemProperty $key -ErrorAction SilentlyContinue)) {
        $m = $a.'HardwareInformation.qwMemorySize'
        if ($m -and [int64]$m -gt $vram) { $vram = [int64]$m }
    }
    [pscustomobject]@{
        RamGB   = [math]::Round($cs.TotalPhysicalMemory / 1GB)
        VramGB  = [math]::Round($vram / 1GB)
        Cores   = ($cpu | Measure-Object NumberOfCores -Sum).Sum
        Threads = ($cpu | Measure-Object NumberOfLogicalProcessors -Sum).Sum
    }
}

# Valores elegidos para este PC.
function Get-LarpAuto($pc) {
    $ram = if ($pc.RamGB -ge 30) { 3072 } elseif ($pc.RamGB -ge 22) { 2048 } elseif ($pc.RamGB -ge 14) { 1024 } else { 0 }
    $budget = if ($pc.VramGB -ge 8 -or $pc.VramGB -eq 0) { 'default' } elseif ($pc.VramGB -ge 6) { '3000' } else { '2000' }
    $helpers = [math]::Max(0, [math]::Min(6, $pc.Cores - 2))
    $reserve = if ($pc.Cores -ge 6) { '2' } else { '0' }
    [ordered]@{
        LARP_DSTORAGE_RAM_MB         = "$ram"
        LARP_HEAP_PASS_THREADS       = "$helpers"
        LARP_MAIN_CORES              = $reserve
        LARP_DRIVER_BACKGROUND_CPUS  = $reserve
        stream_budget                = $budget
    }
}

# Pone los valores elegidos en las variables LARP_* que dicen 'auto' y devuelve el
# presupuesto de texturas que corresponde si options.ini dice 'auto'.
function Set-LarpAuto([string]$streamBudget) {
    $pc = Get-LarpPc
    $auto = Get-LarpAuto $pc
    $done = @()
    foreach ($name in @($auto.Keys | Where-Object { $_ -like 'LARP_*' })) {
        $item = Get-Item "env:$name" -ErrorAction SilentlyContinue
        if ($item -and $item.Value -eq 'auto') {
            if ($auto[$name] -eq '0' -and $name -eq 'LARP_DRIVER_BACKGROUND_CPUS') {
                Remove-Item "env:$name"
            } else {
                Set-Item "env:$name" $auto[$name]
            }
            $done += "$name=$($auto[$name])"
        }
    }
    if ($streamBudget -eq 'auto') {
        $streamBudget = $auto['stream_budget']
        $done += "stream_budget=$streamBudget"
    }
    Write-Host ("ajuste automatico: {0} GB de RAM, {1} GB de VRAM, {2} nucleos ({3} hilos) -> {4}" -f `
        $pc.RamGB, $pc.VramGB, $pc.Cores, $pc.Threads, $(if ($done) { $done -join ', ' } else { 'nada en auto' }))
    $streamBudget
}
