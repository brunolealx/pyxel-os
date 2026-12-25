//! Achar o pendrive e abrir ele para gravacao, com cuidado para nunca pegar outro disco.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::thread::sleep;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::IO::DeviceIoControl;

const GB: u64 = 1_000_000_000;
/// Acima disso e quase certo que seja um HD externo, nao um pendrive.
const MAIOR: u64 = 300 * GB;

#[derive(Clone, PartialEq, Debug)]
pub struct Disco {
    pub numero: u32,
    pub modelo: String,
    serie: String,
    pub tamanho: u64,
    /// Volumes do Windows neste disco (`\\?\Volume{...}\`).
    volumes: Vec<String>,
    /// Pastas por onde se chega neles, como `D:\`.
    pub letras: Vec<PathBuf>,
}

fn utf16(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn texto(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

/// Chama um comando do driver; devolve quantos bytes ele respondeu.
fn comando(f: &File, codigo: u32, entrada: &[u8], saida: &mut [u64]) -> io::Result<usize> {
    let mut n = 0;
    let ok = unsafe {
        DeviceIoControl(f.as_raw_handle(), codigo,
            if entrada.is_empty() { null() } else { entrada.as_ptr() as *const c_void }, entrada.len() as u32,
            if saida.is_empty() { null_mut() } else { saida.as_mut_ptr() as *mut c_void }, (saida.len() * 8) as u32,
            &mut n, null_mut())
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

/// Abre so para perguntar, sem ler nem gravar.
fn consultar(caminho: &str) -> io::Result<File> {
    OpenOptions::new().access_mode(0).share_mode(3).open(caminho)
}

struct Dados { modelo: String, serie: String, tamanho: u64, setor: u32, serve: bool }

fn dados(f: &File) -> io::Result<Dados> {
    let mut pergunta: STORAGE_PROPERTY_QUERY = unsafe { zeroed() };
    pergunta.PropertyId = StorageDeviceProperty;
    pergunta.QueryType = PropertyStandardQuery;
    let bytes = unsafe {
        std::slice::from_raw_parts(&pergunta as *const _ as *const u8, size_of::<STORAGE_PROPERTY_QUERY>())
    };
    let mut buf = [0u64; 512];
    let n = comando(f, IOCTL_STORAGE_QUERY_PROPERTY, bytes, &mut buf)?;
    let d = unsafe { &*(buf.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
    let cru = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n) };
    let campo = |pos: u32| -> String {
        match cru.get(pos as usize..) {
            Some(s) if pos != 0 => {
                let fim = s.iter().position(|b| *b == 0).unwrap_or(s.len());
                String::from_utf8_lossy(&s[..fim]).trim().to_string()
            }
            _ => String::new(),
        }
    };
    let modelo = format!("{} {}", campo(d.VendorIdOffset), campo(d.ProductIdOffset)).trim().to_string();
    let serie = campo(d.SerialNumberOffset);
    let barramento = d.BusType;

    let mut geo = [0u64; 32];
    comando(f, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geo)?;
    let g = unsafe { &*(geo.as_ptr() as *const DISK_GEOMETRY_EX) };
    let removivel = g.Geometry.MediaType == RemovableMedia;
    let serve = if cfg!(feature = "teste-vhd") {
        barramento == BusTypeFileBackedVirtual
    } else {
        barramento == BusTypeUsb && removivel
    };
    Ok(Dados { modelo, serie, tamanho: g.DiskSize as u64, setor: g.Geometry.BytesPerSector, serve })
}

/// Em quais discos fisicos esta este volume.
fn discos_do_volume(volume: &str) -> io::Result<Vec<u32>> {
    let f = consultar(volume.trim_end_matches('\\'))?;
    let mut buf = [0u64; 256];
    comando(&f, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut buf)?;
    let e = unsafe { &*(buf.as_ptr() as *const VOLUME_DISK_EXTENTS) };
    let lista = unsafe { std::slice::from_raw_parts(e.Extents.as_ptr(), e.NumberOfDiskExtents as usize) };
    Ok(lista.iter().map(|x| x.DiskNumber).collect())
}

/// Os discos fisicos que guardam este arquivo ou pasta.
fn discos_de(caminho: &Path) -> io::Result<Vec<u32>> {
    let mut raiz = [0u16; 1024];
    let mut volume = [0u16; 64];
    unsafe {
        if GetVolumePathNameW(utf16(caminho).as_ptr(), raiz.as_mut_ptr(), raiz.len() as u32) == 0
            || GetVolumeNameForVolumeMountPointW(raiz.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    discos_do_volume(&texto(&volume))
}

fn volumes() -> Vec<String> {
    let mut nome = [0u16; 64];
    let mut lista = Vec::new();
    unsafe {
        let busca = FindFirstVolumeW(nome.as_mut_ptr(), nome.len() as u32);
        if busca != INVALID_HANDLE_VALUE {
            loop {
                lista.push(texto(&nome));
                if FindNextVolumeW(busca, nome.as_mut_ptr(), nome.len() as u32) == 0 {
                    break;
                }
            }
            FindVolumeClose(busca);
        }
    }
    lista
}

fn letras(volume: &str) -> Vec<PathBuf> {
    let mut buf = [0u16; 2048];
    let mut n = 0;
    let ok = unsafe {
        GetVolumePathNamesForVolumeNameW(utf16(volume).as_ptr(), buf.as_mut_ptr(), buf.len() as u32, &mut n)
    };
    if ok == 0 {
        return Vec::new();
    }
    buf.split(|c| *c == 0).take_while(|s| !s.is_empty()).map(|s| String::from_utf16_lossy(s).into()).collect()
}

/// O unico pendrive ligado neste PC. Com nenhum ou com mais de um, para.
pub fn achar(minimo: u64) -> Result<Disco, String> {
    let mut windows = [0u16; 512];
    unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
    let mut proibidos = discos_de(Path::new(&texto(&windows)))
        .map_err(|e| format!("Não consegui descobrir qual é o disco do Windows, então parei por segurança.\n\n{e}"))?;
    if let Ok(exe) = std::env::current_exe() {
        proibidos.extend(discos_de(&exe).unwrap_or_default());
    }
    if proibidos.is_empty() {
        return Err("Não consegui descobrir qual é o disco do Windows, então parei por segurança.".into());
    }

    let mut achados = Vec::new();
    for numero in 0..64 {
        let Ok(f) = consultar(&format!(r"\\.\PhysicalDrive{numero}")) else { continue };
        // Leitor de cartao vazio aparece como disco, mas nao responde o tamanho.
        let Ok(d) = dados(&f) else { continue };
        if d.serve && d.tamanho > 0 && !proibidos.contains(&numero) {
            achados.push((numero, d));
        }
    }
    let lista = achados.iter().map(|(_, d)| format!("{}, {}", d.modelo, tamanho(d.tamanho)))
        .collect::<Vec<_>>().join("\n");
    let (numero, d) = match achados.len() {
        0 => return Err("Não achei nenhum pendrive neste PC.\n\nLigue o pendrive e abra este programa de novo.".into()),
        1 => achados.remove(0),
        _ => return Err(format!(
            "Achei mais de um pendrive:\n\n{lista}\n\nDeixe só o que vai receber o Pyxel e abra este programa de novo.")),
    };
    if d.tamanho < minimo {
        return Err(format!("O pendrive é pequeno demais:\n\n{lista}\n\nEle precisa ter pelo menos {}.", tamanho(minimo)));
    }
    if d.tamanho > MAIOR || d.setor != 512 {
        return Err(format!("Este disco não parece um pendrive comum, então parei por segurança:\n\n{lista}"));
    }

    let mut do_disco = Vec::new();
    for v in volumes() {
        let discos = discos_do_volume(&v).unwrap_or_default();
        if discos.contains(&numero) {
            if discos.iter().any(|n| *n != numero) {
                return Err("O pendrive divide uma partição com outro disco, então parei por segurança.".into());
            }
            do_disco.push(v);
        }
    }
    let letras = do_disco.iter().flat_map(|v| letras(v)).collect();
    Ok(Disco { numero, modelo: d.modelo, serie: d.serie, tamanho: d.tamanho, volumes: do_disco, letras })
}

pub fn tamanho(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GB as f64).replace('.', ",")
}

/// O disco aberto para gravar. Enquanto existir, o Windows nao usa o pendrive.
pub struct Aberto {
    pub arquivo: File,
    _travas: Vec<File>,
}

impl Disco {
    pub fn abrir(&self) -> Result<Aberto, String> {
        let mut travas = Vec::new();
        for v in &self.volumes {
            travas.push(travar(v.trim_end_matches('\\')).map_err(|e| format!(
                "Outro programa está usando o pendrive.\n\nFeche as janelas e os programas que estão nele e tente de novo.\n\n{e}"))?);
        }
        let arquivo = OpenOptions::new().read(true).write(true).share_mode(3)
            .custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH)
            .open(format!(r"\\.\PhysicalDrive{}", self.numero))
            .map_err(|e| format!("O Windows não deixou gravar no pendrive.\n\n{e}"))?;
        // O numero do disco pode mudar se algo foi ligado ou tirado depois da pergunta.
        let d = dados(&arquivo).map_err(|e| e.to_string())?;
        if !d.serve || (&d.modelo, &d.serie, d.tamanho) != (&self.modelo, &self.serie, self.tamanho) {
            return Err("O pendrive mudou depois da confirmação. Abra este programa de novo.".into());
        }
        Ok(Aberto { arquivo, _travas: travas })
    }
}

/// Os volumes do pendrive, presos ate isto ser solto.
pub struct Travas(#[allow(dead_code)] Vec<File>);

/// Pede para o Windows olhar de novo as particoes do disco.
#[allow(dead_code)]
pub fn reler(numero: u32) {
    if let Ok(f) = consultar(&format!(r"\\.\PhysicalDrive{numero}")) {
        let _ = comando(&f, IOCTL_DISK_UPDATE_PROPERTIES, &[], &mut []);
    }
}

/// Le o comeco do disco (tabela de particoes), sem gravar nada.
#[allow(dead_code)]
pub fn ler_comeco(numero: u32, bytes: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = OpenOptions::new().read(true).share_mode(3).open(format!(r"\\.\PhysicalDrive{numero}"))?;
    let mut buf = vec![0; bytes];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

/// Tira o volume do ar e segura ele: ninguem mais usa enquanto o arquivo devolvido existir.
fn travar(volume: &str) -> io::Result<File> {
    let mut tentativa = 0;
    loop {
        let f = OpenOptions::new().access_mode(GENERIC_READ | GENERIC_WRITE).share_mode(3).open(volume)?;
        match comando(&f, FSCTL_LOCK_VOLUME, &[], &mut []) {
            Ok(_) => {
                comando(&f, FSCTL_DISMOUNT_VOLUME, &[], &mut [])?;
                return Ok(f);
            }
            Err(e) if tentativa == 40 => return Err(e),
            Err(_) => {}
        }
        tentativa += 1;
        // Um antivirus pode segurar arquivos do pendrive; desmontar solta eles. Depois
        // disso o arquivo aberto nao vale mais, e a trava precisa de um novo.
        if tentativa > 12 {
            let _ = comando(&f, FSCTL_DISMOUNT_VOLUME, &[], &mut []);
        } else {
            sleep(Duration::from_millis(250));
        }
    }
}

impl Aberto {
    /// Fecha o acesso ao disco inteiro, mas continua segurando os volumes: assim outro
    /// programa (o QEMU) pode abrir o disco, e o Windows segue sem usar o pendrive.
    pub fn so_travas(self) -> Travas {
        Travas(self._travas)
    }

    /// Solta o pendrive e pede para o Windows olhar de novo as particoes dele.
    pub fn terminar(self) {
        let _ = self.arquivo.sync_all();
        drop(self._travas);
        let _ = comando(&self.arquivo, IOCTL_DISK_UPDATE_PROPERTIES, &[], &mut []);
    }
}
