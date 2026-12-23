//! Detección de duplicados exactos: tamaño primero, SHA-256 después.
//!
//! Solo describe: devuelve grupos y no mueve, borra ni registra nada. La
//! política (qué copia se conserva y adónde van las demás) es de cada módulo.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use crate::core::hashing::{SMALL_FILE_BYTES, sample_signature, sha256_file_controlled};
use crate::core::inventory::FileEntry;

pub type HashCache = HashMap<PathBuf, (SystemTime, u64, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub sha256: String,
    pub size: u64,
    pub keeper: PathBuf,
    pub copies: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct DuplicateScan {
    pub groups: Vec<DuplicateGroup>,
    pub hashes: HashMap<PathBuf, String>,
    pub warnings: Vec<(PathBuf, String)>,
    pub hashed: usize,
    /// Se alcanzó el plazo antes de revisar todos los candidatos.
    pub incomplete: bool,
}

impl DuplicateScan {
    pub fn duplicate_paths(&self) -> HashSet<PathBuf> {
        self.groups
            .iter()
            .flat_map(|group| group.copies.iter().cloned())
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DuplicateLimits {
    pub deadline: Option<Instant>,
    /// El plazo solo aplica si hay al menos esta cantidad de candidatos.
    pub min_candidates_for_deadline: usize,
}

pub fn find_duplicates(candidates: &[FileEntry], archive: &[FileEntry]) -> DuplicateScan {
    let mut cache = HashCache::new();
    find_duplicates_inner(
        candidates,
        archive,
        &mut cache,
        DuplicateLimits::default(),
        None,
        &mut |_, _| {},
    )
}

/// Igual que `find_duplicates`, reusando hashes ya calculados. El cache se
/// valida por tamaño y fecha: si el archivo cambió, se vuelve a hashear.
pub fn find_duplicates_cached(
    candidates: &[FileEntry],
    archive: &[FileEntry],
    cache: &mut HashCache,
) -> DuplicateScan {
    find_duplicates_inner(
        candidates,
        archive,
        cache,
        DuplicateLimits::default(),
        None,
        &mut |_, _| {},
    )
}

/// Búsqueda de duplicados con plazo opcional, cancelación cooperativa y
/// avance `(procesados, total)`. Los archivos grandes se filtran por una
/// muestra de cabeza y cola antes de hashearlos completos.
pub fn find_duplicates_controlled<F>(
    candidates: &[FileEntry],
    archive: &[FileEntry],
    limits: DuplicateLimits,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> DuplicateScan
where
    F: FnMut(usize, usize),
{
    let mut cache = HashCache::new();
    find_duplicates_inner(
        candidates,
        archive,
        &mut cache,
        limits,
        cancel,
        &mut on_progress,
    )
}

fn stopped(cancel: Option<&AtomicBool>, deadline: Option<Instant>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
        || deadline.is_some_and(|deadline| Instant::now() >= deadline)
}

fn find_duplicates_inner<F>(
    candidates: &[FileEntry],
    archive: &[FileEntry],
    cache: &mut HashCache,
    limits: DuplicateLimits,
    cancel: Option<&AtomicBool>,
    on_progress: &mut F,
) -> DuplicateScan
where
    F: FnMut(usize, usize),
{
    let mut unique: HashMap<&Path, &FileEntry> = HashMap::new();
    for entry in candidates.iter().chain(archive.iter()) {
        if entry.error.is_some() || entry.size == 0 {
            continue;
        }
        unique.entry(entry.path.as_path()).or_insert(entry);
    }

    let archive_paths: HashSet<&Path> = archive.iter().map(|entry| entry.path.as_path()).collect();
    let mut by_size: HashMap<u64, Vec<&FileEntry>> = HashMap::new();
    for entry in unique.into_values() {
        by_size.entry(entry.size).or_default().push(entry);
    }

    let mut groups: Vec<(u64, Vec<&FileEntry>)> = by_size
        .into_iter()
        .filter(|(_, entries)| entries.len() >= 2)
        .collect();
    groups.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    let total_candidates: usize = groups.iter().map(|(_, entries)| entries.len()).sum();
    let deadline = limits
        .deadline
        .filter(|_| total_candidates >= limits.min_candidates_for_deadline);

    let mut scan = DuplicateScan::default();
    on_progress(0, total_candidates);
    if groups.is_empty() {
        return scan;
    }

    let mut full_groups: Vec<HashMap<String, Vec<&FileEntry>>> =
        groups.iter().map(|_| HashMap::new()).collect();
    let mut samples: Vec<HashMap<String, Vec<&FileEntry>>> =
        groups.iter().map(|_| HashMap::new()).collect();
    let mut processed = 0usize;

    // Fase 1: cache, archivos chicos completos y muestra de los grandes.
    'phase1: for (index, (_, entries)) in groups.iter().enumerate() {
        for &entry in entries {
            if stopped(cancel, deadline) {
                scan.incomplete = true;
                break 'phase1;
            }
            let cached = cache.get(&entry.path).and_then(|(mtime, size, digest)| {
                (*mtime == entry.mtime && *size == entry.size).then(|| digest.clone())
            });
            if let Some(digest) = cached {
                scan.hashed += 1;
                scan.hashes.insert(entry.path.clone(), digest.clone());
                full_groups[index].entry(digest).or_default().push(entry);
            } else if entry.size <= SMALL_FILE_BYTES {
                match sha256_file_controlled(&entry.path, cancel, deadline) {
                    Ok(Some(result)) if result.stable => {
                        scan.hashed += 1;
                        cache.insert(
                            entry.path.clone(),
                            (entry.mtime, entry.size, result.sha256.clone()),
                        );
                        scan.hashes
                            .insert(entry.path.clone(), result.sha256.clone());
                        full_groups[index]
                            .entry(result.sha256)
                            .or_default()
                            .push(entry);
                    }
                    Ok(Some(_)) => {
                        scan.warnings
                            .push((entry.path.clone(), "cambió mientras se hasheaba".into()));
                    }
                    Ok(None) => {
                        scan.incomplete = true;
                        break 'phase1;
                    }
                    Err(error) => {
                        scan.warnings.push((entry.path.clone(), error.to_string()));
                    }
                }
            } else {
                match sample_signature(&entry.path) {
                    Ok(signature) => {
                        samples[index].entry(signature).or_default().push(entry);
                    }
                    Err(error) => {
                        scan.warnings.push((entry.path.clone(), error.to_string()));
                    }
                }
            }
            processed += 1;
            on_progress(processed, total_candidates);
        }
    }

    // Fase 2: SHA-256 completo solo para muestras que comparten tamaño y firma.
    if !scan.incomplete {
        let pending_full: usize = samples
            .iter()
            .flat_map(|buckets| buckets.values())
            .filter(|bucket| bucket.len() >= 2)
            .map(|bucket| bucket.len())
            .sum();
        let total_work = total_candidates + pending_full;
        on_progress(total_candidates, total_work);
        let mut done = total_candidates;
        'phase2: for (index, buckets) in samples.iter().enumerate() {
            for bucket in buckets.values() {
                if bucket.len() < 2 {
                    continue;
                }
                for &entry in bucket {
                    if stopped(cancel, deadline) {
                        scan.incomplete = true;
                        break 'phase2;
                    }
                    match sha256_file_controlled(&entry.path, cancel, deadline) {
                        Ok(Some(result)) if result.stable => {
                            scan.hashed += 1;
                            cache.insert(
                                entry.path.clone(),
                                (entry.mtime, entry.size, result.sha256.clone()),
                            );
                            scan.hashes
                                .insert(entry.path.clone(), result.sha256.clone());
                            full_groups[index]
                                .entry(result.sha256)
                                .or_default()
                                .push(entry);
                        }
                        Ok(Some(_)) => {
                            scan.warnings
                                .push((entry.path.clone(), "cambió mientras se hasheaba".into()));
                        }
                        Ok(None) => {
                            scan.incomplete = true;
                            break 'phase2;
                        }
                        Err(error) => {
                            scan.warnings.push((entry.path.clone(), error.to_string()));
                        }
                    }
                    done += 1;
                    on_progress(done, total_work);
                }
            }
        }
        if scan.incomplete {
            on_progress(done, total_work);
        }
    } else {
        on_progress(processed, total_candidates);
    }

    for by_digest in full_groups {
        for (sha256, same) in by_digest {
            if same.len() < 2 {
                continue;
            }
            if !same
                .iter()
                .any(|entry| !archive_paths.contains(entry.path.as_path()))
            {
                continue;
            }
            let keeper = *same
                .iter()
                .min_by_key(|entry| keeper_key(entry, &archive_paths))
                .expect("el grupo tiene al menos dos entradas");

            let mut files: Vec<PathBuf> = same.iter().map(|entry| entry.path.clone()).collect();
            files.sort();
            let mut copies: Vec<PathBuf> = same
                .iter()
                .filter(|entry| entry.path != keeper.path)
                .map(|entry| entry.path.clone())
                .collect();
            copies.sort();

            scan.groups.push(DuplicateGroup {
                sha256,
                size: keeper.size,
                keeper: keeper.path.clone(),
                copies,
                files,
            });
        }
    }

    scan.groups
        .sort_by_key(|group| group.keeper.to_string_lossy().to_lowercase());
    scan
}

/// Preferencia: ya clasificado, después más antiguo, después mejor ruta.
fn keeper_key(entry: &FileEntry, archive_paths: &HashSet<&Path>) -> (u8, SystemTime, String) {
    let archived = if archive_paths.contains(entry.path.as_path()) {
        0
    } else {
        1
    };
    (
        archived,
        entry.mtime,
        entry.path.to_string_lossy().to_lowercase(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    use crate::core::hashing::sha256_file;

    fn entry(path: &Path) -> FileEntry {
        let metadata = fs::metadata(path).unwrap();
        FileEntry {
            path: path.to_path_buf(),
            size: metadata.len(),
            mtime: metadata.modified().unwrap(),
            error: None,
        }
    }

    fn set_mtime(path: &Path, seconds: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)),
        )
        .unwrap();
    }

    #[test]
    fn detecta_dos_identicos() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "mismo contenido").unwrap();
        fs::write(&second, "mismo contenido").unwrap();
        set_mtime(&first, 1_000);

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert_eq!(scan.groups.len(), 1);
        let group = &scan.groups[0];
        assert_eq!(group.keeper, first);
        assert_eq!(group.copies, vec![second.clone()]);
        assert_eq!(scan.hashed, 2);
    }

    #[test]
    fn no_agrupa_contenido_distinto_del_mismo_tamano() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "aaaa").unwrap();
        fs::write(&second, "bbbb").unwrap();

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert!(scan.groups.is_empty());
        assert_eq!(scan.hashed, 2);
        assert_eq!(scan.hashes.len(), 2);
    }

    #[test]
    fn no_hashea_tamanos_unicos() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "uno").unwrap();
        fs::write(&second, "dosdos").unwrap();

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert!(scan.groups.is_empty());
        assert_eq!(scan.hashed, 0);
        assert!(scan.hashes.is_empty());
    }

    #[test]
    fn no_agrupa_archivos_vacios() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "").unwrap();
        fs::write(&second, "").unwrap();

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert!(scan.groups.is_empty());
        assert_eq!(scan.hashed, 0);
    }

    #[test]
    fn conserva_el_que_ya_esta_en_el_archivo() {
        let root = tempfile::tempdir().unwrap();
        let candidate = root.path().join("Descargas").join("factura.pdf");
        fs::create_dir(candidate.parent().unwrap()).unwrap();
        fs::write(&candidate, "pdf").unwrap();
        let archived = root.path().join("Clasificado").join("factura.pdf");
        fs::create_dir(archived.parent().unwrap()).unwrap();
        fs::write(&archived, "pdf").unwrap();
        set_mtime(&archived, 2_000);
        set_mtime(&candidate, 1_000);

        let scan = find_duplicates(&[entry(&candidate)], &[entry(&archived)]);

        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.groups[0].keeper, archived);
        assert_eq!(scan.groups[0].copies, vec![candidate.clone()]);
        assert!(scan.duplicate_paths().contains(&candidate));
    }

    #[test]
    fn no_reporta_duplicados_que_ya_vivian_en_el_archivo() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.pdf");
        let second = root.path().join("b.pdf");
        fs::write(&first, "pdf").unwrap();
        fs::write(&second, "pdf").unwrap();

        let scan = find_duplicates(&[], &[entry(&first), entry(&second)]);

        assert!(scan.groups.is_empty());
    }

    #[test]
    fn conserva_el_mas_antiguo() {
        let root = tempfile::tempdir().unwrap();
        let new = root.path().join("nuevo.txt");
        let old = root.path().join("viejo.txt");
        fs::write(&new, "igual").unwrap();
        fs::write(&old, "igual").unwrap();
        set_mtime(&new, 2_000);
        set_mtime(&old, 1_000);

        let scan = find_duplicates(&[entry(&new), entry(&old)], &[]);

        assert_eq!(scan.groups[0].keeper, old);
    }

    #[test]
    fn archivo_ilegible_no_rompe_el_grupo() {
        let root = tempfile::tempdir().unwrap();
        let readable = root.path().join("a.txt");
        fs::write(&readable, "igual").unwrap();
        let missing = root.path().join("no-existe.txt");

        let scan = find_duplicates(
            &[
                entry(&readable),
                FileEntry {
                    path: missing.clone(),
                    size: 5,
                    mtime: UNIX_EPOCH,
                    error: None,
                },
            ],
            &[],
        );

        assert!(scan.groups.is_empty());
        assert_eq!(scan.warnings.len(), 1);
        assert_eq!(scan.warnings[0].0, missing);
    }

    #[test]
    fn grupo_con_dos_archivados_deja_solo_el_candidato_como_copia() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("archive").join("viejo.pdf");
        let second = root.path().join("archive").join("nuevo.pdf");
        fs::create_dir(first.parent().unwrap()).unwrap();
        fs::write(&first, "pdf").unwrap();
        fs::write(&second, "pdf").unwrap();
        set_mtime(&first, 1_000);
        set_mtime(&second, 2_000);
        let candidate = root.path().join("Descargas").join("copia.pdf");
        fs::create_dir(candidate.parent().unwrap()).unwrap();
        fs::write(&candidate, "pdf").unwrap();

        let scan = find_duplicates(&[entry(&candidate)], &[entry(&first), entry(&second)]);

        assert_eq!(scan.groups.len(), 1);
        let group = &scan.groups[0];
        assert_eq!(group.keeper, first);
        let copies: HashSet<PathBuf> = group.copies.iter().cloned().collect();
        assert_eq!(copies, HashSet::from([second, candidate.clone()]));
        assert!(scan.duplicate_paths().contains(&candidate));
    }

    #[test]
    fn usa_el_cache_de_hashes() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "aaaa").unwrap();
        fs::write(&second, "bbbb").unwrap();
        let first_entry = entry(&first);
        let second_entry = entry(&second);
        let mut cache = HashCache::new();
        cache.insert(
            first_entry.path.clone(),
            (first_entry.mtime, first_entry.size, "hash-falso".into()),
        );
        cache.insert(
            second_entry.path.clone(),
            (second_entry.mtime, second_entry.size, "hash-falso".into()),
        );

        let scan = find_duplicates_cached(&[first_entry, second_entry], &[], &mut cache);

        assert_eq!(scan.groups.len(), 1);
    }

    #[test]
    fn invalida_el_cache_si_cambia_la_fecha() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "igual").unwrap();
        fs::write(&second, "igual").unwrap();
        let first_entry = entry(&first);
        let second_entry = entry(&second);
        let real_sha = sha256_file(&first).unwrap().sha256;
        let mut cache = HashCache::new();
        cache.insert(
            first_entry.path.clone(),
            (UNIX_EPOCH, first_entry.size, "hash-viejo".into()),
        );
        cache.insert(
            second_entry.path.clone(),
            (second_entry.mtime, second_entry.size, "hash-viejo".into()),
        );

        let scan = find_duplicates_cached(
            &[first_entry.clone(), second_entry.clone()],
            &[],
            &mut cache,
        );

        assert_eq!(scan.hashes[&first_entry.path], real_sha);
        assert_eq!(scan.hashes[&second_entry.path], "hash-viejo");
        assert!(scan.groups.is_empty());
    }

    #[test]
    fn detecta_identicos_grandes_con_muestra() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.bin");
        let second = root.path().join("b.bin");
        let content: Vec<u8> = (0..(SMALL_FILE_BYTES as usize * 2))
            .map(|index| (index % 251) as u8)
            .collect();
        fs::write(&first, &content).unwrap();
        fs::write(&second, &content).unwrap();

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.hashed, 2);
        assert!(!scan.incomplete);
    }

    #[test]
    fn descarta_grandes_distintos_por_muestra_sin_hash_completo() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.bin");
        let second = root.path().join("b.bin");
        let size = SMALL_FILE_BYTES as usize * 2;
        let a = vec![1_u8; size];
        let mut b = vec![1_u8; size];
        b[size - 1] = 2;
        fs::write(&first, &a).unwrap();
        fs::write(&second, &b).unwrap();

        let scan = find_duplicates(&[entry(&first), entry(&second)], &[]);

        assert!(scan.groups.is_empty());
        assert_eq!(scan.hashed, 0);
        assert!(scan.hashes.is_empty());
    }

    #[test]
    fn marca_incompleto_si_vencio_el_plazo() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "mismo").unwrap();
        fs::write(&second, "mismo").unwrap();
        let expired = Instant::now() - Duration::from_secs(1);

        let scan = find_duplicates_controlled(
            &[entry(&first), entry(&second)],
            &[],
            DuplicateLimits {
                deadline: Some(expired),
                ..DuplicateLimits::default()
            },
            None,
            |_, _| {},
        );

        assert!(scan.incomplete);
        assert!(scan.groups.is_empty());
    }

    #[test]
    fn plazo_no_aplica_si_hay_pocos_candidatos() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "mismo").unwrap();
        fs::write(&second, "mismo").unwrap();
        let expired = Instant::now() - Duration::from_secs(1);

        let scan = find_duplicates_controlled(
            &[entry(&first), entry(&second)],
            &[],
            DuplicateLimits {
                deadline: Some(expired),
                min_candidates_for_deadline: 100,
            },
            None,
            |_, _| {},
        );

        assert!(!scan.incomplete);
        assert_eq!(scan.groups.len(), 1);
    }

    #[test]
    fn cancelacion_corta_la_busqueda() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("a.txt");
        let second = root.path().join("b.txt");
        fs::write(&first, "mismo").unwrap();
        fs::write(&second, "mismo").unwrap();
        let cancelled = AtomicBool::new(true);

        let scan = find_duplicates_controlled(
            &[entry(&first), entry(&second)],
            &[],
            DuplicateLimits::default(),
            Some(&cancelled),
            |_, _| {},
        );

        assert!(scan.incomplete);
        assert!(scan.groups.is_empty());
    }
}
