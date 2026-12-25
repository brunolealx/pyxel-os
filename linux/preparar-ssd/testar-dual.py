#!/usr/bin/env python3
"""Testa o caminho inteiro em um PC virtual (UEFI com Secure Boot, SSD NVMe):
instala o Windows, separa o espaco, instala o Pyxel pelo pendrive e liga os dois.

Uso: testar-dual.py windows PASTA windows.iso
     testar-dual.py pyxel PASTA pyxel-espaco-teste.exe pendrive.img
O primeiro instala o Windows e deixa ssd.img e vars.fd na pasta, para reaproveitar.
Precisa de: qemu-system-x86 ovmf genisoimage gdisk ntfs-3g, /dev/kvm e root.
"""
import hashlib, os, shutil, socket, subprocess, sys, time
from pathlib import Path

etapa = sys.argv[1]
pasta = Path(sys.argv[2]).resolve()
pasta.mkdir(parents=True, exist_ok=True)
SSD, VARS, MON = pasta / "ssd.img", pasta / "vars.fd", pasta / "mon"
TECLAS = {" ": "spc", "\n": "ret"}


class PC:
    """Um PC ligado. Os dispositivos extras valem so para esta ligada."""

    def __init__(self, *extra):
        MON.unlink(missing_ok=True)
        self.p = subprocess.Popen([
            "qemu-system-x86_64", "-accel", "kvm", "-cpu", "host,hv-relaxed,hv-vapic,hv-spinlocks=0x1fff,hv-time,hv-vpindex,hv-synic,hv-stimer", "-smp", "4", "-m", "6144",
            "-machine", "q35,smm=on", "-global", "driver=cfi.pflash01,property=secure,value=on",
            "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.ms.fd",
            "-drive", f"if=pflash,format=raw,file={VARS}",
            "-drive", f"file={SSD},format=raw,if=none,id=ssd,cache=unsafe,discard=unmap",
            "-device", "nvme,drive=ssd,serial=ssd1", "-device", "qemu-xhci", "-device", "usb-kbd",
            "-rtc", "base=localtime", "-nic", "none", "-display", "none", "-vga", "std",
            "-monitor", f"unix:{MON},server,nowait", *extra])
        while not MON.exists():
            time.sleep(0.1)

    def monitor(self, *comandos):
        with socket.socket(socket.AF_UNIX) as s:
            s.connect(str(MON))
            for c in comandos:
                s.sendall(c.encode() + b"\n")
                time.sleep(0.08)
            time.sleep(0.5)

    def digita(self, texto):
        self.monitor(*(f"sendkey {TECLAS.get(t, t)} 20" for t in texto))

    def foto(self, nome):
        self.monitor(f"screendump {pasta}/{nome}.png -f png")

    def espera_desligar(self, minutos, nome):
        inicio = time.time()
        fim = inicio + minutos * 60
        minuto = 0
        while self.p.poll() is None:
            if time.time() > fim:
                self.foto(nome + "-parado")
                self.p.kill()
                raise SystemExit(f"FALHOU: {nome} não terminou em {minutos} minutos")
            time.sleep(5)
            if time.time() - inicio > minuto * 60:
                self.foto(f"{nome}-{minuto:02}")
                minuto += 1


def roda(*c):
    return subprocess.run(c, check=True, capture_output=True, text=True).stdout


def afirmar(ok, texto):
    if not ok:
        raise SystemExit(f"FALHOU: {texto}")
    print("ok:", texto, flush=True)


def particoes():
    """(inicio, fim, tipo, guid) de cada uma, em setores."""
    r = []
    for l in roda("sfdisk", "-d", SSD).splitlines():
        if "start=" in l:
            c = dict(x.strip().split("=", 1) for x in l.split(" : ", 1)[1].split(",") if "=" in x)
            inicio = int(c["start"])
            r.append((inicio, inicio + int(c["size"]), c["type"].lower(), c["uuid"].lower()))
    return sorted(r)


def soma(inicio, fim):
    h = hashlib.sha256()
    with open(SSD, "rb") as f:
        f.seek(inicio * 512)
        falta = (fim - inicio) * 512
        while falta:
            b = f.read(min(1 << 22, falta))
            h.update(b)
            falta -= len(b)
    return h.hexdigest()


def le_do_windows(windows, *nomes):
    """Le arquivos do C: com o PC desligado."""
    m = pasta / "c"
    m.mkdir(exist_ok=True)
    roda("mount", "-t", "ntfs-3g", "-o", f"ro,loop,offset={windows[0] * 512},sizelimit={(windows[1] - windows[0]) * 512}", SSD, m)
    try:
        return [(m / n).read_text("utf-8-sig", "replace") if (m / n).exists() else "" for n in nomes]
    finally:
        roda("umount", m)


# So para o PC virtual: a instalacao nao pergunta nada, e a cada ligada o Windows
# confere os arquivos, anota em C:\teste\ligou.txt e desliga.
NS = 'xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS"'
RESPOSTAS = f"""<?xml version="1.0" encoding="utf-8"?>
<unattend xmlns="urn:schemas-microsoft-com:unattend">
 <settings pass="windowsPE">
  <component name="Microsoft-Windows-International-Core-WinPE" {NS}>
   <SetupUILanguage><UILanguage>en-US</UILanguage></SetupUILanguage>
   <InputLocale>en-US</InputLocale><SystemLocale>en-US</SystemLocale><UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale>
  </component>
  <component name="Microsoft-Windows-Setup" {NS}>
   <RunSynchronous>
    {"".join(f'<RunSynchronousCommand wcm:action="add"><Order>{i}</Order><Path>reg add HKLM\\SYSTEM\\Setup\\LabConfig /v {v} /t REG_DWORD /d 1 /f</Path></RunSynchronousCommand>' for i, v in enumerate(("BypassTPMCheck", "BypassCPUCheck", "BypassRAMCheck", "BypassStorageCheck"), 1))}
   </RunSynchronous>
   <DiskConfiguration><Disk wcm:action="add"><DiskID>0</DiskID><WillWipeDisk>true</WillWipeDisk>
    <CreatePartitions>
     <CreatePartition wcm:action="add"><Order>1</Order><Type>EFI</Type><Size>100</Size></CreatePartition>
     <CreatePartition wcm:action="add"><Order>2</Order><Type>MSR</Type><Size>16</Size></CreatePartition>
     <CreatePartition wcm:action="add"><Order>3</Order><Type>Primary</Type><Extend>true</Extend></CreatePartition>
    </CreatePartitions>
    <ModifyPartitions>
     <ModifyPartition wcm:action="add"><Order>1</Order><PartitionID>1</PartitionID><Format>FAT32</Format></ModifyPartition>
     <ModifyPartition wcm:action="add"><Order>2</Order><PartitionID>3</PartitionID><Format>NTFS</Format><Letter>C</Letter></ModifyPartition>
    </ModifyPartitions>
   </Disk></DiskConfiguration>
   <ImageInstall><OSImage>
    <InstallFrom><MetaData wcm:action="add"><Key>/IMAGE/INDEX</Key><Value>1</Value></MetaData></InstallFrom>
    <InstallTo><DiskID>0</DiskID><PartitionID>3</PartitionID></InstallTo>
   </OSImage></ImageInstall>
   <UserData><AcceptEula>true</AcceptEula></UserData>
  </component>
 </settings>
 <settings pass="specialize">
  <component name="Microsoft-Windows-Deployment" {NS}>
   <RunSynchronous><RunSynchronousCommand wcm:action="add"><Order>1</Order>
    <Path>reg add HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\OOBE /v BypassNRO /t REG_DWORD /d 1 /f</Path>
   </RunSynchronousCommand></RunSynchronous>
  </component>
 </settings>
 <settings pass="oobeSystem">
  <component name="Microsoft-Windows-International-Core" {NS}>
   <InputLocale>en-US</InputLocale><SystemLocale>en-US</SystemLocale><UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale>
  </component>
  <component name="Microsoft-Windows-Shell-Setup" {NS}>
   <TimeZone>E. South America Standard Time</TimeZone>
   <OOBE><HideEULAPage>true</HideEULAPage><HideOnlineAccountScreens>true</HideOnlineAccountScreens><HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE><ProtectYourPC>3</ProtectYourPC></OOBE>
   <UserAccounts><LocalAccounts><LocalAccount wcm:action="add"><Name>teste</Name><Group>Administrators</Group><Password><Value>teste</Value><PlainText>true</PlainText></Password></LocalAccount></LocalAccounts></UserAccounts>
   <AutoLogon><Enabled>true</Enabled><Username>teste</Username><Password><Value>teste</Value><PlainText>true</PlainText></Password><LogonCount>1</LogonCount></AutoLogon>
   <FirstLogonCommands><SynchronousCommand wcm:action="add"><Order>1</Order>
    <CommandLine>powershell -ExecutionPolicy Bypass -Command "foreach ($d in [IO.DriveInfo]::GetDrives()) {{ $f = $d.Name + 'primeira.ps1'; if (Test-Path $f) {{ &amp; $f }} }}"</CommandLine>
   </SynchronousCommand></FirstLogonCommands>
  </component>
 </settings>
</unattend>"""

PRIMEIRA = r"""

New-Item -ItemType Directory C:\teste -Force | Out-Null
$b = New-Object byte[] 32MB
1..10 | % { (New-Object Random $_).NextBytes($b); [IO.File]::WriteAllBytes("C:\teste\arquivo$_", $b) }
Get-FileHash C:\teste\arquivo* | % { $_.Hash } | Set-Content C:\teste\somas.txt
# A cada ligada, roda o ligada.ps1 do CD
'foreach ($d in [IO.DriveInfo]::GetDrives()) { $f = $d.Name + "ligada.ps1"; if (Test-Path $f) { & $f } }' | Set-Content C:\teste\tarefa.ps1
schtasks /create /tn teste /sc onstart /ru SYSTEM /rl highest /tr "powershell -ExecutionPolicy Bypass -File C:\teste\tarefa.ps1"
shutdown /s /t 5
"""

LIGADA = r"""
Start-Sleep 45
if (-not (Test-Path C:\teste\espaco.txt)) {
    & "$PSScriptRoot\espaco.exe" 2>&1 | Out-File C:\teste\espaco.txt -Encoding utf8
} else {
    $somas = (Get-FileHash C:\teste\arquivo* | % { $_.Hash }) -join ","
    $iguais = $somas -eq ((Get-Content C:\teste\somas.txt) -join ",")
    "arquivos=$iguais exame=$(Repair-Volume -DriveLetter C -Scan) boot=$(Confirm-SecureBootUEFI)" | Out-File C:\teste\ligou.txt -Append -Encoding utf8
}
shutdown /s /t 5
"""

def cd(nome, **arquivos):
    d = pasta / nome
    d.mkdir(exist_ok=True)
    for n, conteudo in arquivos.items():
        (d / n.replace("_", ".")).write_bytes(conteudo if isinstance(conteudo, bytes) else conteudo.encode())
    roda("genisoimage", "-quiet", "-J", "-r", "-o", pasta / f"{nome}.iso", d)
    return ["-drive", f"file={pasta}/{nome}.iso,media=cdrom,if=none,id={nome},readonly=on", "-device", f"ide-cd,bus=ide.1,drive={nome}"]


# ---- 1. Windows
if etapa == "windows":
    SSD.unlink(missing_ok=True)
    roda("truncate", "-s", "120G", SSD)
    shutil.copy("/usr/share/OVMF/OVMF_VARS_4M.ms.fd", VARS)
    print("Instalando o Windows...", flush=True)
    pc = PC("-drive", f"file={Path(sys.argv[3]).resolve()},media=cdrom,if=none,id=cd,readonly=on",
            "-device", "ide-cd,bus=ide.0,drive=cd,bootindex=1",
            *cd("respostas", autounattend_xml=RESPOSTAS, primeira_ps1=PRIMEIRA))
    for _ in range(12):  # Press any key to boot from CD
        pc.digita(" ")
        time.sleep(1)
    pc.espera_desligar(60, "1-windows")
    print(*particoes(), sep="\n")
    raise SystemExit

exe, pendrive = (Path(a).resolve() for a in sys.argv[3:5])
antes = particoes()
CD = cd("extras", ligada_ps1=LIGADA, espaco_exe=exe.read_bytes())

# ---- 2. O programa, dentro do Windows
print("Separando o espaço...", flush=True)
PC(*CD).espera_desligar(20, "2-espaco")
windows = max(particoes(), key=lambda p: p[1] - p[0])
print(le_do_windows(windows, "teste/espaco.txt")[0], flush=True)
separado = particoes()
print(*separado, sep="\n")
RAIZ, ESP = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
raiz = [p for p in separado if p[2] == RAIZ]
boot = [p for p in separado if raiz and p[1] == raiz[0][0] and p[2] == ESP]
afirmar(len(raiz) == len(boot) == 1, "o Windows criou o espaço do Pyxel")
afirmar(raiz[0][1] - raiz[0][0] > 49 * 2**21, "com quase 50 GB")
do_windows = [p for p in separado if p not in raiz + boot]
afirmar([p[0::3] for p in do_windows] == [p[0::3] for p in antes], "as outras partições continuam no lugar")

# ---- 3. O Windows liga depois de encolher
print("Ligando o Windows...", flush=True)
PC(*CD).espera_desligar(20, "3-windows-encolhido")
ligou = le_do_windows(windows, "teste/ligou.txt")[0].split("\n")[:-1]
print(ligou)
afirmar(ligou == ["arquivos=True exame=NoErrorsFound boot=True"], "o Windows liga, com os arquivos iguais")

# ---- 4. O Pyxel do pendrive
print("Instalando o Pyxel...", flush=True)
somas = [soma(p[0], p[1]) for p in do_windows]
tabela = particoes()
pc = PC("-drive", f"file={pendrive},format=raw,if=none,id=u,cache=unsafe", "-device", "usb-storage,drive=u,bootindex=1,removable=on")
time.sleep(50)
pc.foto("4-pendrive")
pc.digita("instalar\n")
time.sleep(5)
pc.digita("instalar\n")
time.sleep(150)
pc.foto("5-instalado")
pc.digita("desligar\n")
pc.espera_desligar(2, "5-desligando")
afirmar(particoes() == tabela, "a tabela de partições não mudou")
afirmar([soma(p[0], p[1]) for p in do_windows] == somas, "nenhum byte das partições do Windows mudou")

# ---- 5. O Pyxel pelo SSD, e a protecao das particoes do Windows
print("Ligando o Pyxel pelo SSD...", flush=True)
pc = PC()
time.sleep(60)
pc.digita("clear\nefibootmgr\ndiscos\n")
time.sleep(3)
pc.foto("6-pyxel-no-ssd")
pc.digita("desligar\n")
pc.espera_desligar(2, "6-desligando")
afirmar([soma(p[0], p[1]) for p in do_windows] == somas, "ligar o Pyxel não muda o Windows")

# ---- 6. O Windows, escolhido no menu do Pyxel
print("Ligando o Windows pelo menu...", flush=True)
pc = PC(*CD)
time.sleep(6)
pc.foto("7-menu")
pc.monitor("sendkey down", "sendkey ret")
pc.espera_desligar(20, "8-windows-pelo-menu")
ligou = le_do_windows(windows, "teste/ligou.txt")[0].split("\n")[:-1]
print(ligou)
afirmar(ligou == ["arquivos=True exame=NoErrorsFound boot=True"] * 2, "o Windows liga pelo menu, com os arquivos iguais")

# ---- 7. E o Pyxel continua em primeiro
pc = PC()
time.sleep(50)
pc.foto("9-pyxel-de-novo")
pc.digita("desligar\n")
pc.espera_desligar(2, "9-desligando")
print("TUDO CERTO")
