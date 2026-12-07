//! SHA-256 en streaming. Nunca carga el archivo completo en memoria.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const BUFFER_SIZE: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashResult {
    pub sha256: String,
    pub size: u64,
    pub mtime: SystemTime,
    pub stable: bool,
}

/// Calcula el SHA-256 y detecta si el archivo cambió durante la lectura.
pub fn sha256_file(path: &Path) -> std::io::Result<HashResult> {
    let file = File::open(path)?;
    let before = file.metadata()?;
    let mut reader = BufReader::with_capacity(BUFFER_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; BUFFER_SIZE];

    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    let after = reader.get_ref().metadata()?;
    let before_mtime = before.modified().unwrap_or(UNIX_EPOCH);
    let after_mtime = after.modified().unwrap_or(UNIX_EPOCH);

    Ok(HashResult {
        sha256: hex::encode(hasher.finalize()),
        size: before.len(),
        mtime: before_mtime,
        stable: before.len() == after.len() && before_mtime == after_mtime,
    })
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
}
