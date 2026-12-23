//! SHA-256 en streaming. Nunca carga el archivo completo en memoria.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const BUFFER_SIZE: usize = 256 * 1024;
/// Tamaño de la muestra de cabeza y cola para descartar duplicados falsos.
pub const SAMPLE_BYTES: usize = 4096;
/// Los archivos hasta este tamaño se hashean completos directamente.
pub const SMALL_FILE_BYTES: u64 = (SAMPLE_BYTES * 8) as u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashResult {
    pub sha256: String,
    pub size: u64,
    pub mtime: SystemTime,
    pub stable: bool,
}

fn aborted(cancel: Option<&AtomicBool>, deadline: Option<Instant>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
        || deadline.is_some_and(|deadline| Instant::now() >= deadline)
}

/// Calcula el SHA-256 y detecta si el archivo cambió durante la lectura.
pub fn sha256_file(path: &Path) -> std::io::Result<HashResult> {
    let file = File::open(path)?;
    hash_reader(file, None, None)?
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Interrupted, "lectura interrumpida"))
}

/// Igual que `sha256_file`, pero devuelve `None` si se canceló o venció el
/// plazo antes de terminar. Revisa ambas condiciones en cada bloque leído.
pub fn sha256_file_controlled(
    path: &Path,
    cancel: Option<&AtomicBool>,
    deadline: Option<Instant>,
) -> std::io::Result<Option<HashResult>> {
    if aborted(cancel, deadline) {
        return Ok(None);
    }
    let file = File::open(path)?;
    hash_reader(file, cancel, deadline)
}

fn hash_reader(
    file: File,
    cancel: Option<&AtomicBool>,
    deadline: Option<Instant>,
) -> std::io::Result<Option<HashResult>> {
    let before = file.metadata()?;
    let mut reader = BufReader::with_capacity(BUFFER_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; BUFFER_SIZE];

    loop {
        if aborted(cancel, deadline) {
            return Ok(None);
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    let after = reader.get_ref().metadata()?;
    let before_mtime = before.modified().unwrap_or(UNIX_EPOCH);
    let after_mtime = after.modified().unwrap_or(UNIX_EPOCH);

    Ok(Some(HashResult {
        sha256: hex::encode(hasher.finalize()),
        size: before.len(),
        mtime: before_mtime,
        stable: before.len() == after.len() && before_mtime == after_mtime,
    }))
}

/// Firma rápida con los primeros y últimos `SAMPLE_BYTES` del archivo.
/// Sirve solo para descartar candidatos; los duplicados se confirman con
/// SHA-256 completo.
pub fn sample_signature(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());
    let mut buffer = [0_u8; SAMPLE_BYTES];
    if len > 0 {
        let head = SAMPLE_BYTES.min(len as usize);
        file.read_exact(&mut buffer[..head])?;
        hasher.update(&buffer[..head]);
        if len > SAMPLE_BYTES as u64 {
            let tail_start = len - SAMPLE_BYTES as u64;
            file.seek(SeekFrom::Start(tail_start))?;
            file.read_exact(&mut buffer)?;
            hasher.update(buffer);
        }
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn coincide_con_el_hash_conocido() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.txt");
        fs::write(&path, b"hola mundo").unwrap();

        let result = sha256_file(&path).unwrap();

        assert_eq!(
            result.sha256,
            "0b894166d3336435c800bea36ff21b29eaa801a52f584c006c49289a0dcf6e2f"
        );
        assert_eq!(result.size, 10);
        assert!(result.stable);
    }

    #[test]
    fn archivo_vacio() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("vacio.bin");
        fs::write(&path, b"").unwrap();

        let result = sha256_file(&path).unwrap();

        assert_eq!(
            result.sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(result.size, 0);
        assert!(result.stable);
    }

    #[test]
    fn hash_controlado_respeta_cancelacion_y_plazo() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.bin");
        fs::write(&path, vec![7_u8; 128 * 1024]).unwrap();

        let cancelled = AtomicBool::new(true);
        let result = sha256_file_controlled(&path, Some(&cancelled), None).unwrap();
        assert!(result.is_none());

        let expired = Instant::now() - std::time::Duration::from_secs(1);
        let result = sha256_file_controlled(&path, None, Some(expired)).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn firma_rapida_distingue_cola() {
        let root = tempfile::tempdir().unwrap();
        let same_head_a = root.path().join("a.bin");
        let same_head_b = root.path().join("b.bin");
        let mut a = vec![1_u8; SAMPLE_BYTES * 3];
        a[SAMPLE_BYTES * 2] = 9;
        let mut b = vec![1_u8; SAMPLE_BYTES * 3];
        b[SAMPLE_BYTES * 2] = 8;
        fs::write(&same_head_a, &a).unwrap();
        fs::write(&same_head_b, &b).unwrap();

        assert_ne!(
            sample_signature(&same_head_a).unwrap(),
            sample_signature(&same_head_b).unwrap()
        );
    }
}
