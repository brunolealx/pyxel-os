# Separa espaco para o Pyxel ao lado do Windows. Quem mexe no disco e o proprio Windows
# (modulo Storage): encolhe a particao dele e cria duas novas no espaco que sobrou.
# Nenhuma outra particao muda. Escreve um JSON no fim.
#   -Etapa conferir   so olha
#   -Etapa fazer      confere de novo e faz
# -Letra e -Falhar existem para o testar.ps1: outro disco, e um erro no meio do caminho.
param([string]$Etapa = "conferir", [string]$Letra = "C", [int64]$GB = 50, [switch]$Falhar)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false

$TipoBoot = "{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}"
$TipoRaiz = "{4f68bce3-e8cd-4db1-96e7-fbcaf984b709}"   # o comando instalar do Pyxel procura este
$TamanhoBoot = 300MB

function Fim($dados) { "RESULTADO " + (ConvertTo-Json $dados -Compress); exit 0 }
function Para($motivo) { Fim @{ ok = $false; motivo = $motivo } }
function Em($bytes) { [math]::Floor($bytes / 1GB) }
function Particoes($numero) {
    @(Get-Partition -DiskNumber $numero | Sort-Object Offset | ForEach-Object { "$($_.Guid) $($_.Offset) $($_.Size) $($_.GptType)" })
}

function Conferir {
    $c = Get-Partition -DriveLetter $Letra
    $disco = Get-Disk -Number $c.DiskNumber
    $volume = Get-Volume -DriveLetter $Letra
    $todas = @(Get-Partition -DiskNumber $disco.Number)

    if ($disco.PartitionStyle -ne "GPT") { Para "O disco do Windows usa o formato antigo (MBR). Este programa não serve para ele." }
    if ($disco.BusType -in "USB", "iSCSI", "SD", "MMC") { Para "O Windows não está em um disco interno comum." }
    if ($disco.LogicalSectorSize -ne 512) { Para "O disco usa setores de um tamanho que o Pyxel ainda não conhece." }
    if ($volume.FileSystem -ne "NTFS") { Para "O disco $($Letra): não está em NTFS." }
    if ($todas | Where-Object { $_.GptType -in "{5808c8aa-7e8f-42e0-85d2-e1e90434cfb3}", "{af9b60a0-1431-4f62-bc68-3311714a69ad}" }) {
        Para "O disco do Windows é dinâmico, e isso não é seguro de mudar."
    }
    if ($todas | Where-Object GptType -eq $TipoRaiz) { Para "O espaço do Pyxel já está separado neste disco. No Pyxel do pendrive, digite instalar." }

    if ($disco.HealthStatus -ne "Healthy" -or $disco.OperationalStatus -ne "Online") { Para "O Windows diz que o disco não está saudável. Melhor não mexer nele." }
    if ($volume.HealthStatus -ne "Healthy") { Para "O Windows diz que o $($Letra): tem problemas. Melhor não mexer nele." }
    $fisico = Get-PhysicalDisk | Where-Object DeviceId -eq "$($disco.Number)"
    if ($fisico -and $fisico.HealthStatus -ne "Healthy") { Para "O SSD está avisando que pode falhar. Melhor não mexer nele, e copiar logo os seus arquivos." }

    # 0 = sem criptografia nenhuma. Com o BitLocker, mudar o boot faz o Windows pedir a chave.
    try {
        $espaco = "root/cimv2/Security/MicrosoftVolumeEncryption"
        $cripto = Get-CimInstance -Namespace $espaco -ClassName Win32_EncryptableVolume -Filter "DriveLetter='$($Letra):'"
        $estado = if ($cripto) { (Invoke-CimMethod -InputObject $cripto -MethodName GetConversionStatus).ConversionStatus } else { 0 }
    } catch {
        # Sem o BitLocker no Windows, a classe nem existe
        if (Get-Service BDESVC -ErrorAction SilentlyContinue) { Para "Não consegui ver se o BitLocker está ligado, então parei por segurança." }
        $estado = 0
    }
    if ($estado -ne 0) { Para "O disco do Windows está criptografado (BitLocker ou Criptografia do dispositivo). Mudar o boot assim pode fazer o Windows pedir a chave de recuperação." }

    $reinicio = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
        "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired"
    if ($reinicio | Where-Object { Test-Path $_ }) { Para "O Windows tem uma atualização esperando reiniciar. Reinicie o computador e abra este programa de novo." }

    $bateria = @(Get-CimInstance Win32_Battery)
    if ($bateria.Count -and ($bateria | Where-Object BatteryStatus -eq 1)) { Para "Ligue o notebook na tomada e abra este programa de novo." }

    $limite = Get-PartitionSupportedSize -DriveLetter $Letra
    # Deixa pelo menos 20 GB livres para o Windows
    $podeTirar = [math]::Min($c.Size - $limite.SizeMin, $volume.SizeRemaining - 20GB)
    $tirar = [int64][math]::Min($GB * 1GB, [math]::Floor($podeTirar / 1GB) * 1GB)
    if ($tirar -lt 20GB) { Para "Só dá para tirar $([math]::Max(0, (Em $podeTirar))) GB do $($Letra):, e o Pyxel precisa de 20 GB. Pode faltar espaço livre, ou haver arquivos que o Windows não consegue mudar de lugar." }

    @{ particao = $c; disco = $disco; volume = $volume; tirar = $tirar }
}

try {
    $x = Conferir
    $c = $x.particao; $disco = $x.disco

    if ($Etapa -ne "fazer") {
        # O chkdsk do Windows, com ele em uso e sem corrigir nada
        $exame = Repair-Volume -DriveLetter $Letra -Scan
        if ("$exame" -ne "NoErrorsFound") { Para "O exame do Windows achou erros no $($Letra): ($exame). Corrija antes de continuar." }
        Fim @{ ok = $true; modelo = $disco.FriendlyName.Trim(); disco = (Em $disco.Size); tirar = (Em $x.tirar)
            antes = (Em $c.Size); depois = (Em ($c.Size - $x.tirar)); livre = (Em ($x.volume.SizeRemaining - $x.tirar)) }
    }

    # Guarda como estava
    $copia = "$env:SystemDrive\pyxel\antes-do-ssd-" + (Get-Date -Format yyyyMMdd-HHmmss)
    New-Item -ItemType Directory $copia -Force | Out-Null
    Get-Partition -DiskNumber $disco.Number | Select-Object PartitionNumber, DriveLetter, Offset, Size, GptType, Guid |
        ConvertTo-Json | Set-Content "$copia\particoes.json" -Encoding UTF8
    bcdedit.exe /export "$copia\bcd" | Out-Null
    if ($LASTEXITCODE) { Para "Não consegui guardar uma cópia do boot do Windows." }
    $fluxo = [IO.File]::Open("\\.\PhysicalDrive$($disco.Number)", "Open", "Read", "ReadWrite")
    $inicio = New-Object byte[] 1MB
    $lidos = $fluxo.Read($inicio, 0, $inicio.Length)
    $fluxo.Close()
    if ($lidos -ne 1MB) { Para "Não consegui guardar uma cópia da tabela de partições." }
    [IO.File]::WriteAllBytes("$copia\tabela.bin", $inicio)

    $antes = Particoes $disco.Number
    $fimAntigo = $c.Offset + $c.Size
    # Arredonda para baixo, em MB inteiros
    $novoFim = [int64][math]::Floor(($fimAntigo - $x.tirar) / 1MB) * 1MB
    $novas = @()
    try {
        Resize-Partition -DriveLetter $Letra -Size ($novoFim - $c.Offset)
        $c2 = Get-Partition -DriveLetter $Letra
        if ($c2.Offset -ne $c.Offset -or ($c2.Offset + $c2.Size) -gt $novoFim) { throw "o Windows não encolheu como o esperado" }
        $boot = New-Partition -DiskNumber $disco.Number -Offset $novoFim -Size $TamanhoBoot -GptType $TipoBoot
        $novas += $boot
        if ($Falhar) { throw "erro de teste" }
        $inicioRaiz = $novoFim + $TamanhoBoot
        $raiz = New-Partition -DiskNumber $disco.Number -Offset $inicioRaiz -Size ([int64][math]::Floor(($fimAntigo - $inicioRaiz) / 1MB) * 1MB) -GptType $TipoRaiz
        $novas += $raiz
        if ($boot.Offset -ne $novoFim -or $boot.Size -ne $TamanhoBoot -or $raiz.Offset -ne $inicioRaiz) { throw "as partições novas saíram do lugar" }
        # Tirando as duas novas e o tamanho do Windows, tudo tem que estar igual
        $minhas = $novas | ForEach-Object Guid
        $depois = @(Particoes $disco.Number | Where-Object { $_.Split(" ")[0] -notin $minhas -and $_ -notlike "$($c.Guid) *" })
        $esperado = @($antes | Where-Object { $_ -notlike "$($c.Guid) *" })
        if (Compare-Object $esperado $depois) { throw "outra partição mudou" }
    } catch {
        $erro = "$_"
        # Desfaz: tira so o que este programa criou e devolve o espaco ao Windows
        foreach ($p in $novas) { Get-Partition -DiskNumber $disco.Number | Where-Object Guid -eq $p.Guid | Remove-Partition -Confirm:$false }
        Resize-Partition -DriveLetter $Letra -Size $c.Size
        Para "O Windows não conseguiu separar o espaço, e eu desfiz a mudança: $erro"
    }
    $v = Get-Volume -DriveLetter $Letra
    Fim @{ ok = $true; separado = (Em $raiz.Size); saudavel = ($v.HealthStatus -eq "Healthy"); copia = $copia }
} catch {
    Para "O Windows respondeu com um erro: $_"
}
