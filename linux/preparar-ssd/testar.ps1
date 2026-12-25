# Testa o preparar.ps1 com discos virtuais. Uso: testar.ps1, como administrador
$ErrorActionPreference = "Stop"
$script = "$PSScriptRoot\src\preparar.ps1"
# O PowerShell do Windows so entende acentos em UTF-8 com a marca no comeco, como o programa faz
$comMarca = "$env:TEMP\preparar.ps1"
[IO.File]::WriteAllText($comMarca, [IO.File]::ReadAllText($script), [Text.UTF8Encoding]::new($true))
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

function Afirmar($ok, $texto) {
    if (-not $ok) { throw "FALHOU: $texto" }
    Write-Host "ok: $texto"
}

function DiskPart($linhas) {
    $linhas | Set-Content "$env:TEMP\dp.txt"
    $saida = diskpart.exe /s "$env:TEMP\dp.txt"
    if ($LASTEXITCODE) { throw ($saida -join "`n") }
}

function Preparar($letra, $etapa, $extra = @()) {
    $saida = powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $comMarca -Etapa $etapa -Letra $letra @extra
    Write-Host ($saida -join "`n")
    ($saida | Where-Object { $_ -like "RESULTADO *" } | Select-Object -Last 1).Substring(10) | ConvertFrom-Json
}

# Como o de um PC: boot, reservada, Windows e recuperacao no fim
function NovoDisco($nome, $letra, $gb, $estilo = "gpt") {
    $vhd = "$env:TEMP\$nome.vhdx"
    $mb = $gb * 1024
    $linhas = "create vdisk file=`"$vhd`" maximum=$mb type=expandable", "attach vdisk", "convert $estilo"
    if ($estilo -eq "gpt") { $linhas += "create partition efi size=100", "format fs=fat32 quick" }
    $linhas += "create partition primary size=$($mb - 1000)", "format fs=ntfs quick label=$nome", "assign letter=$letra"
    if ($estilo -eq "gpt") { $linhas += "create partition primary size=600", "format fs=ntfs quick", "set id=de94bba4-06d1-4d40-a16a-bfd50179d6ac" }
    DiskPart $linhas
    (Get-DiskImage $vhd).Number
}

function Tabela($numero) { (Get-Partition -DiskNumber $numero | Sort-Object Offset | ForEach-Object { "$($_.Guid) $($_.Offset) $($_.Size) $($_.GptType)" }) -join "`n" }

$n = NovoDisco grande V 200
$b = [byte[]]::new(64MB); [Random]::new(1).NextBytes($b)
1..5 | ForEach-Object { [IO.File]::WriteAllBytes("V:\arquivo$_", $b) }
$soma = (Get-FileHash V:\arquivo3).Hash
$antes = Tabela $n

$r = Preparar V conferir
Afirmar ($r.ok -and $r.tirar -eq 50) "confere e propõe 50 GB"
Afirmar ((Tabela $n) -eq $antes) "conferir não muda nada"

$r = Preparar V fazer @("-Falhar")
Afirmar (-not $r.ok -and $r.motivo -like "*desfiz*erro de teste*") "um erro no meio é avisado"
Afirmar ((Tabela $n) -eq $antes) "e tudo volta como era"

$r = Preparar V fazer
Afirmar ($r.ok -and $r.separado -eq 49 -and $r.saudavel) "separa o espaço"
$depois = @(Get-Partition -DiskNumber $n | Sort-Object Offset)
Write-Host (Tabela $n)
Afirmar ($depois.Count -eq ($antes -split "`n").Count + 2) "criou duas partições"
$boot = $depois | Where-Object { $_.GptType -eq "{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}" -and $_.Size -eq 300MB }
$raiz = $depois | Where-Object GptType -eq "{4f68bce3-e8cd-4db1-96e7-fbcaf984b709}"
Afirmar ($boot.Offset + $boot.Size -eq $raiz.Offset) "uma ao lado da outra"
Afirmar ((Get-FileHash V:\arquivo3).Hash -eq $soma) "os arquivos continuam iguais"
Afirmar ("$(Repair-Volume -DriveLetter V -Scan)" -eq "NoErrorsFound") "o exame do Windows não acha erros"
Afirmar ((Get-ChildItem $r.copia).Count -eq 3) "guardou como estava"

$r = Preparar V fazer
Afirmar (-not $r.ok -and $r.motivo -like "*já está separado*") "a segunda vez não faz nada"

$p = NovoDisco pequeno W 35
$antes = Tabela $p
$r = Preparar W fazer
Afirmar (-not $r.ok -and $r.motivo -like "*precisa de 20 GB*") "sem espaço, recusa"
Afirmar ((Tabela $p) -eq $antes) "e não muda nada"

NovoDisco antigo X 100 mbr | Out-Null
$r = Preparar X fazer
Afirmar (-not $r.ok -and $r.motivo -like "*MBR*") "disco MBR, recusa"
Write-Host "TUDO CERTO"
