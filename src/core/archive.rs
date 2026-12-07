//! Extracción segura de ZIP, 7z y RAR.
//!
//! Todos los formatos comparten las mismas reglas: se extrae a una carpeta
//! temporal junto al destino, se rechazan rutas fuera del destino, symlinks,
//! hardlinks, entradas anti-item y archivos que superen los límites. Solo si
//! todo termina bien, la carpeta temporal se renombra al destino final.
//!
//! Aviso de licencia del motor RAR (`unrar-rs`):
//! "UnRAR source code may be used in any software to handle RAR archives without
//! limitations free of charge, but cannot be used to develop RAR (WinRAR)
//! compatible archiver and to re-create RAR compression algorithm, which is
//! proprietary. Distribution of modified UnRAR source code in separate form or
//! as a part of other software is permitted, provided that full text of this
//! paragraph, starting from "UnRAR source code" words, is included in license,
//! or in documentation if license is not available, and in source code comments
//! of resulting package."

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use sevenz_rust2::{ArchiveReader, Password};
use unrar_rs::RarArchive;
use zip::ZipArchive;

const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZ,
    Rar,
}

impl ArchiveKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("zip") {
            Some(Self::Zip)
        } else if extension.eq_ignore_ascii_case("7z") {
            Some(Self::SevenZ)
        } else if extension.eq_ignore_ascii_case("rar") {
            Some(Self::Rar)
        } else {
            None
        }
    }
}

pub fn is_supported_archive(path: &Path) -> bool {
    ArchiveKind::from_path(path).is_some()
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("no se pudo abrir {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("ZIP inválido: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("7z inválido: {0}")]
    SevenZ(String),
    #[error("RAR inválido: {0}")]
    Rar(String),
    #[error("formato de archivo no soportado: {0}")]
    Unsupported(PathBuf),
    #[error("entrada insegura: {0}")]
    UnsafeEntry(String),
    #[error("el archivo supera el límite de {0} archivos")]
    TooManyFiles(usize),
    #[error("el archivo supera el límite de {0} bytes")]
    TooLarge(u64),
}

#[derive(Debug, Clone)]
pub struct UnpackReport {
    pub output: PathBuf,
    pub files: u64,
    pub bytes: u64,
}

pub fn extract_archive(archive: &Path, output: &Path) -> Result<UnpackReport, ArchiveError> {
    match ArchiveKind::from_path(archive) {
        Some(ArchiveKind::Zip) => extract_zip(archive, output),
        Some(ArchiveKind::SevenZ) => extract_7z(archive, output),
        Some(ArchiveKind::Rar) => extract_rar(archive, output),
        None => Err(ArchiveError::Unsupported(archive.to_path_buf())),
    }
}

pub fn extract_zip(archive: &Path, output: &Path) -> Result<UnpackReport, ArchiveError> {
    let staging = Staging::new(output)?;
    let file = fs::File::open(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?;
    let mut zip = ZipArchive::new(file)?;
    if zip.len() > MAX_FILES {
        return Err(ArchiveError::TooManyFiles(MAX_FILES));
    }

    let mut counters = Counters::default();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let relative = safe_relative_path(&name)?;
        if is_symlink(&entry) {
            return Err(ArchiveError::UnsafeEntry(format!("{name}: symlink")));
        }
        if entry.is_dir() {
            staging.create_dir(&relative)?;
            continue;
        }
        let size = entry.size();
        let (target, mut out) = staging.prepare_file(&relative, size, &mut counters)?;
        let copied = {
            let mut limited = LimitedWriter::new(&mut out, size);
            io::copy(&mut entry, &mut limited).map_err(|source| ArchiveError::Io {
                path: target.clone(),
                source,
            })?
        };
        if copied != size {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{name}: tamaño declarado {size} pero extraído {copied}"
            )));
        }
    }

    staging.commit(output)?;
    Ok(UnpackReport {
        output: output.to_path_buf(),
        files: counters.files,
        bytes: counters.bytes,
    })
}

fn extract_7z(archive: &Path, output: &Path) -> Result<UnpackReport, ArchiveError> {
    let staging = Staging::new(output)?;
    let mut reader = ArchiveReader::open(archive, Password::empty())
        .map_err(|error| ArchiveError::SevenZ(error.to_string()))?;
    if reader.archive().files.len() > MAX_FILES {
        return Err(ArchiveError::TooManyFiles(MAX_FILES));
    }

    let mut counters = Counters::default();
    let mut failure = None;
    let result = reader.for_each_entries(|entry, input| {
        if let Err(error) = extract_7z_entry(&staging, entry, input, &mut counters) {
            failure = Some(error);
            return Ok(false);
        }
        Ok(true)
    });
    if let Some(error) = failure {
        return Err(error);
    }
    result.map_err(|error| ArchiveError::SevenZ(error.to_string()))?;

    staging.commit(output)?;
    Ok(UnpackReport {
        output: output.to_path_buf(),
        files: counters.files,
        bytes: counters.bytes,
    })
}

fn extract_7z_entry(
    staging: &Staging,
    entry: &sevenz_rust2::ArchiveEntry,
    input: &mut dyn Read,
    counters: &mut Counters,
) -> Result<(), ArchiveError> {
    let name = entry.name();
    let relative = safe_relative_path(name)?;
    if entry.is_anti_item() {
        return Err(ArchiveError::UnsafeEntry(format!("{name}: anti-item")));
    }
    if entry.has_windows_attributes && entry.windows_attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(ArchiveError::UnsafeEntry(format!("{name}: reparse point")));
    }
    if entry.is_directory() {
        staging.create_dir(&relative)?;
        return Ok(());
    }

    let size = entry.size();
    let (target, mut out) = staging.prepare_file(&relative, size, counters)?;
    let copied = {
        let mut limited = LimitedWriter::new(&mut out, size);
        io::copy(input, &mut limited).map_err(|source| ArchiveError::Io {
            path: target.clone(),
            source,
        })?
    };
    if copied != size {
        return Err(ArchiveError::UnsafeEntry(format!(
            "{name}: tamaño declarado {size} pero extraído {copied}"
        )));
    }
    Ok(())
}

fn extract_rar(archive: &Path, output: &Path) -> Result<UnpackReport, ArchiveError> {
    let staging = Staging::new(output)?;
    let file = fs::File::open(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?;
    let mut rar = RarArchive::open(file).map_err(|error| ArchiveError::Rar(error.to_string()))?;
    rar.set_verify(true);
    if rar.more_volumes() {
        return Err(ArchiveError::UnsafeEntry(
            "RAR multi-volumen no soportado".into(),
        ));
    }
    if rar.len() > MAX_FILES {
        return Err(ArchiveError::TooManyFiles(MAX_FILES));
    }

    let mut counters = Counters::default();
    for index in 0..rar.len() {
        let entry = rar
            .by_index(index)
            .map_err(|error| ArchiveError::Rar(error.to_string()))?;
        let info = entry.info().clone();
        if info.is_symlink || info.is_hardlink || info.is_file_copy {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{}: enlace no soportado",
                info.raw_name
            )));
        }
        if info.is_encrypted {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{}: archivo cifrado",
                info.raw_name
            )));
        }
        let relative = safe_relative_path(&info.raw_name)?;
        if entry.is_dir() {
            staging.create_dir(&relative)?;
            continue;
        }
        let Some(size) = entry.size() else {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{}: tamaño desconocido",
                info.raw_name
            )));
        };
        let (_target, mut out) = staging.prepare_file(&relative, size, &mut counters)?;
        let copied = entry
            .copy_to(&mut LimitedWriter::new(&mut out, size))
            .map_err(|error| ArchiveError::Rar(error.to_string()))?;
        if copied != size {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{}: tamaño declarado {size} pero extraído {copied}",
                info.raw_name
            )));
        }
    }

    staging.commit(output)?;
    Ok(UnpackReport {
        output: output.to_path_buf(),
        files: counters.files,
        bytes: counters.bytes,
    })
}

struct Staging {
    dir: tempfile::TempDir,
}

impl Staging {
    fn new(output: &Path) -> Result<Self, ArchiveError> {
        if output.exists() {
            return Err(ArchiveError::Io {
                path: output.to_path_buf(),
                source: io::Error::new(io::ErrorKind::AlreadyExists, "el destino ya existe"),
            });
        }
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| ArchiveError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        let dir = tempfile::Builder::new()
            .prefix(".filekeeper-unpack-")
            .tempdir_in(parent)
            .map_err(|source| ArchiveError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        Ok(Self { dir })
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn create_dir(&self, relative: &Path) -> Result<(), ArchiveError> {
        let target = self.path().join(relative);
        fs::create_dir_all(&target).map_err(|source| ArchiveError::Io {
            path: target,
            source,
        })
    }

    fn prepare_file(
        &self,
        relative: &Path,
        size: u64,
        counters: &mut Counters,
    ) -> Result<(PathBuf, fs::File), ArchiveError> {
        counters.files += 1;
        if counters.files as usize > MAX_FILES {
            return Err(ArchiveError::TooManyFiles(MAX_FILES));
        }
        if size > MAX_ENTRY_BYTES {
            return Err(ArchiveError::TooLarge(MAX_ENTRY_BYTES));
        }
        counters.bytes = counters.bytes.saturating_add(size);
        if counters.bytes > MAX_BYTES {
            return Err(ArchiveError::TooLarge(MAX_BYTES));
        }

        let target = self.path().join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| ArchiveError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
            .map_err(|source| ArchiveError::Io {
                path: target.clone(),
                source,
            })?;
        Ok((target, out))
    }

    fn commit(self, output: &Path) -> Result<(), ArchiveError> {
        let path = self.dir.keep();
        if let Err(source) = fs::rename(&path, output) {
            let _ = fs::remove_dir_all(&path);
            return Err(ArchiveError::Io {
                path: output.to_path_buf(),
                source,
            });
        }
        Ok(())
    }
}

#[derive(Default)]
struct Counters {
    files: u64,
    bytes: u64,
}

struct LimitedWriter<W> {
    inner: W,
    remaining: u64,
}

impl<W> LimitedWriter<W> {
    fn new(inner: W, limit: u64) -> Self {
        Self {
            inner,
            remaining: limit,
        }
    }
}

impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "el contenido supera el tamaño declarado",
            ));
        }
        let allowed = buffer.len().min(self.remaining as usize);
        let written = self.inner.write(&buffer[..allowed])?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn has_unsafe_component(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    })
}

fn safe_relative_path(name: &str) -> Result<PathBuf, ArchiveError> {
    if name.is_empty() || name.contains('\0') {
        return Err(ArchiveError::UnsafeEntry(name.to_string()));
    }
    let normalized = name.replace('\\', "/");
    let bytes = normalized.as_bytes();
    if normalized.starts_with('/')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return Err(ArchiveError::UnsafeEntry(name.to_string()));
    }

    let mut relative = PathBuf::new();
    for component in normalized.split('/') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." || component.contains(':') || is_windows_reserved_component(component)
        {
            return Err(ArchiveError::UnsafeEntry(name.to_string()));
        }
        relative.push(component);
    }
    if relative.as_os_str().is_empty() || has_unsafe_component(&relative) {
        return Err(ArchiveError::UnsafeEntry(name.to_string()));
    }
    Ok(relative)
}

fn is_windows_reserved_component(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component).trim_end();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return true;
    }
    let upper = stem.to_ascii_uppercase();
    (upper.starts_with("COM") || upper.starts_with("LPT"))
        && upper.len() == 4
        && matches!(upper.as_bytes()[3], b'1'..=b'9')
}

fn is_symlink<R: Read + ?Sized>(entry: &zip::read::ZipFile<'_, R>) -> bool {
    entry
        .unix_mode()
        .is_some_and(|mode| mode & 0o170000 == 0o120000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn make_zip(path: &Path, entries: &[(&str, &[u8], u32)]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, content, mode) in entries {
            let options = SimpleFileOptions::default()
                .system(zip::System::Unix)
                .external_attributes(*mode << 16);
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    fn make_7z(path: &Path, entries: &[(&str, &[u8], u32)]) {
        let mut writer = ArchiveWriter::create(path).unwrap();
        for (name, content, attributes) in entries {
            let entry = ArchiveEntry {
                name: (*name).to_string(),
                has_stream: true,
                size: content.len() as u64,
                has_windows_attributes: *attributes != 0,
                windows_attributes: *attributes,
                ..Default::default()
            };
            writer.push_archive_entry(entry, Some(*content)).unwrap();
        }
        writer.finish().unwrap();
    }

    fn rar_vint(mut value: u64) -> Vec<u8> {
        let mut result = Vec::new();
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            result.push(byte);
            if value == 0 {
                return result;
            }
        }
    }

    fn rar_header(header_type: u64, type_body: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&rar_vint(header_type));
        body.extend_from_slice(&rar_vint(0));
        body.extend_from_slice(type_body);
        let size = rar_vint(body.len() as u64);
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&size);
        hasher.update(&body);
        let mut result = hasher.finalize().to_le_bytes().to_vec();
        result.extend_from_slice(&size);
        result.extend_from_slice(&body);
        result
    }

    fn make_rar5(path: &Path, name: &str, content: &[u8], attributes: u64) {
        let mut archive = Vec::new();
        archive.extend_from_slice(&[0x52, 0x61, 0x72, 0x21, 0x1a, 0x07, 0x01, 0x00]);
        archive.extend_from_slice(&rar_header(1, &rar_vint(0)));

        let mut type_body = Vec::new();
        type_body.extend_from_slice(&rar_vint(0x0004));
        type_body.extend_from_slice(&rar_vint(content.len() as u64));
        type_body.extend_from_slice(&rar_vint(attributes));
        type_body.extend_from_slice(&crc32fast::hash(content).to_le_bytes());
        type_body.extend_from_slice(&rar_vint(0));
        type_body.extend_from_slice(&rar_vint(1));
        type_body.extend_from_slice(&rar_vint(name.len() as u64));
        type_body.extend_from_slice(name.as_bytes());
        let mut file_header = Vec::new();
        file_header.extend_from_slice(&rar_vint(2));
        file_header.extend_from_slice(&rar_vint(0x0002));
        file_header.extend_from_slice(&rar_vint(content.len() as u64));
        file_header.extend_from_slice(&type_body);
        let size = rar_vint(file_header.len() as u64);
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&size);
        hasher.update(&file_header);
        archive.extend_from_slice(&hasher.finalize().to_le_bytes());
        archive.extend_from_slice(&size);
        archive.extend_from_slice(&file_header);
        archive.extend_from_slice(content);
        archive.extend_from_slice(&rar_header(5, &rar_vint(0)));
        fs::write(path, archive).unwrap();
    }

    #[test]
    fn limited_writer_corta_y_falla_al_excederse() {
        let mut out = Vec::new();
        let mut writer = LimitedWriter::new(&mut out, 3);

        assert_eq!(writer.write(b"hola").unwrap(), 3);
        assert!(writer.write(b"x").is_err());
        assert_eq!(out, b"hol");
    }

    #[test]
    fn extrae_un_zip_valido() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bueno.zip");
        make_zip(&archive, &[("docs/a.txt", b"hola", 0o644)]);
        let output = dir.path().join("salida");

        let report = extract_zip(&archive, &output).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 4);
        assert_eq!(fs::read(output.join("docs/a.txt")).unwrap(), b"hola");
    }

    #[test]
    fn rechaza_zip_slip_y_no_escribe_fuera() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("malo.zip");
        make_zip(&archive, &[("../fuera.txt", b"malo", 0o644)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!dir.path().join("fuera.txt").exists());
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("link.zip");
        make_zip(&archive, &[("link", b"destino", 0o120777)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
    }

    #[test]
    fn rechaza_ruta_absoluta() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("abs.zip");
        make_zip(&archive, &[("/absoluta.txt", b"x", 0o644)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_destino_existente() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        make_zip(&archive, &[("a.txt", b"a", 0o644)]);
        let output = dir.path().join("salida");
        fs::create_dir(&output).unwrap();

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::Io { .. }));
    }

    #[test]
    fn extrae_un_7z_valido() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bueno.7z");
        make_7z(&archive, &[("docs/a.txt", b"hola 7z", 0)]);
        let output = dir.path().join("salida");

        let report = extract_archive(&archive, &output).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 7);
        assert_eq!(fs::read(output.join("docs/a.txt")).unwrap(), b"hola 7z");
    }

    #[test]
    fn rechaza_7z_slip_y_no_escribe_fuera() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("malo.7z");
        make_7z(&archive, &[("../fuera.txt", b"malo", 0)]);
        let output = dir.path().join("salida");

        let error = extract_archive(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!dir.path().join("fuera.txt").exists());
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_7z_reparse_point() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("link.7z");
        make_7z(
            &archive,
            &[("link", b"destino", FILE_ATTRIBUTE_REPARSE_POINT)],
        );
        let output = dir.path().join("salida");

        let error = extract_archive(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!output.exists());
    }

    #[test]
    fn extrae_un_rar5_valido() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bueno.rar");
        make_rar5(&archive, "docs/a.txt", b"hola rar", 0o100644);
        let output = dir.path().join("salida");

        let report = extract_archive(&archive, &output).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 8);
        assert_eq!(fs::read(output.join("docs/a.txt")).unwrap(), b"hola rar");
    }

    #[test]
    fn rechaza_rar_slip_y_no_escribe_fuera() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("malo.rar");
        make_rar5(&archive, "../fuera.txt", b"malo", 0o100644);
        let output = dir.path().join("salida");

        let error = extract_archive(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!dir.path().join("fuera.txt").exists());
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_rar_con_nombre_reservado() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("con.rar");
        make_rar5(&archive, "CON.txt", b"x", 0o100644);
        let output = dir.path().join("salida");

        let error = extract_archive(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!output.exists());
    }
}
