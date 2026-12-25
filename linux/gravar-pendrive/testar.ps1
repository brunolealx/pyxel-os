# Testa o gravador com discos virtuais. Uso, como administrador: testar.ps1 PASTA
# A pasta tem teste.exe (feito com --features teste-vhd), normal.exe, img e as partes.
param([string]$pasta)
$ErrorActionPreference = "Stop"
$pasta = (Resolve-Path $pasta).Path
$tamanhoImg = (Get-Item "$pasta\img").Length

function Afirmar($ok, $texto) {
    if (-not $ok) { throw "FALHOU: $texto" }
    Write-Host "ok: $texto"
}

function DiskPart($linhas) {
    $linhas | Set-Content "$env:TEMP\dp.txt"
    $saida = diskpart.exe /s "$env:TEMP\dp.txt"
    if ($LASTEXITCODE) { throw ($saida -join "`n") }
}

function NovoDisco($nome, $letra) {
    $vhd = "$env:TEMP\$nome.vhd"
    DiskPart "create vdisk file=`"$vhd`" maximum=8192 type=expandable", "attach vdisk", "create partition primary size=3000",
        "format fs=fat32 quick label=$nome", "assign letter=$letra", "create partition primary", "format fs=ntfs quick"
    New-Item -ItemType Directory "${letra}:\EFI\boot\repo\.git" -Force | Out-Null
    "pyxel do zero" | Set-Content "${letra}:\EFI\boot\Pyxel.exe"
    "objeto" | Set-Content "${letra}:\EFI\boot\repo\.git\objeto"
    (Get-DiskImage $vhd).Number
}

function Soma($numero, $bytes) {
    $d = [IO.File]::Open("\\.\PhysicalDrive$numero", "Open", "Read", "ReadWrite")
    $h = [Security.Cryptography.IncrementalHash]::CreateHash("SHA256")
    $b = [byte[]]::new(4MB)
    for ($feito = 0; $feito -lt $bytes; $feito += $n) {
        $n = $d.Read($b, 0, [Math]::Min($b.Length, $bytes - $feito))
        $h.AppendData($b, 0, $n)
    }
    $d.Close()
    [Convert]::ToHexString($h.GetHashAndReset())
}

# Quais MB do disco nao batem com a imagem
function Diferentes($numero) {
    $d = [IO.File]::Open("\\.\PhysicalDrive$numero", "Open", "Read", "ReadWrite")
    $i = [IO.File]::OpenRead("$pasta\img")
    $x = [byte[]]::new(1MB); $y = [byte[]]::new(1MB)
    for ($mb = 0; $mb -lt $tamanhoImg / 1MB; $mb++) {
        $d.ReadExactly($x, 0, 1MB); $i.ReadExactly($y, 0, 1MB)
        if (-not [Linq.Enumerable]::SequenceEqual($x, $y)) {
            $mb
            $n = 0
            for ($k = 0; $k -lt 1MB -and $n -lt 24; $k++) {
                if ($x[$k] -ne $y[$k]) { Write-Host ("  MB {0} byte {1:x}: {2:x2} era {3:x2}" -f $mb, $k, $x[$k], $y[$k]); $n++ }
            }
        }
    }
    $d.Close(); $i.Close()
}

function Rodar { $script:saida = (& "$pasta\teste.exe" 2>&1) -join "`n"; $script:codigo = $LASTEXITCODE; Write-Host $saida }

$certa = (Get-FileHash "$pasta\img" -Algorithm SHA256).Hash

Rodar
Afirmar ($codigo -eq 1 -and $saida -match "nenhum pendrive") "sem pendrive, para"

$a = NovoDisco "AAA" "P"
# O Windows mexe sozinho nos arquivos de sistema de um disco montado, entao a prova e o
# primeiro MB (a tabela de particoes, que a gravacao apaga antes de tudo) e o arquivo.
$antes = Soma $a 1MB
function Intacto { (Soma $a 1MB) -eq $antes -and (Get-Content "P:\EFI\boot\Pyxel.exe") -eq "pyxel do zero" }

# O programa de verdade so aceita USB: o disco virtual nao pode ser tocado
$p = Start-Process "$pasta\normal.exe" -PassThru
Start-Sleep 12
Afirmar (-not $p.HasExited -and $p.MainWindowTitle -eq "Pyxel no pendrive") "o programa normal mostra um aviso"
$p.Kill()
Afirmar (Intacto) "o programa normal nao toca em disco que nao e USB"

$b = NovoDisco "BBB" "Q"
Rodar
Afirmar ($codigo -eq 1 -and $saida -match "mais de um") "com dois pendrives, para"
Afirmar (Intacto) "com dois pendrives, nao apaga nada"
Dismount-DiskImage "$env:TEMP\BBB.vhd" | Out-Null

# Um programa com arquivo aberto no pendrive, como um antivirus
$preso = [IO.File]::Open("P:\EFI\boot\Pyxel.exe", "Open", "Read", "ReadWrite")
Rodar
$preso.Dispose()
Afirmar ($codigo -eq 0) "grava mesmo com um arquivo aberto"
$dif = @(Diferentes $a); Write-Host "MB diferentes: $dif"
Afirmar ((Soma $a $tamanhoImg) -eq $certa) "o disco ficou igual a imagem"
Afirmar ((Get-Content "C:\pyxel\copia-do-pendrive\Pyxel.exe") -eq "pyxel do zero") "copiou a EFI\boot"
Afirmar (Test-Path "C:\pyxel\copia-do-pendrive\repo\.git\objeto") "copiou as subpastas"
$partes = Get-Partition -DiskNumber $a
$partes | Format-Table | Out-String | Write-Host
Afirmar ((Get-Disk $a).PartitionStyle -eq "GPT" -and $partes.Count -eq 3) "o Windows ve as tres particoes novas"

Rodar
Afirmar ($codigo -eq 0 -and (Soma $a $tamanhoImg) -eq $certa) "grava de novo por cima do Pyxel"
Dismount-DiskImage "$env:TEMP\AAA.vhd" | Out-Null
Write-Host "TUDO CERTO"
