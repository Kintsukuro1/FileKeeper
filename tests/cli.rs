use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, UNIX_EPOCH};

use chrono::Datelike;

mod common;

struct Env {
    _dir: tempfile::TempDir,
    downloads: PathBuf,
    data: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("Descargas");
        let data = dir.path().join("data");
        fs::create_dir_all(&downloads).unwrap();
        Self {
            _dir: dir,
            downloads,
            data,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_filekeeper"))
            .args(args)
            .env("FILEKEEPER_DATA_DIR", &self.data)
            .env("FILEKEEPER_DB_PATH", self.data.join("fk.db"))
            .env("FILEKEEPER_DOWNLOADS_ROOT", &self.downloads)
            .env("FILEKEEPER_RULES_PATH", self.data.join("rules.yaml"))
            .env("FILEKEEPER_UNPACK_ARCHIVES", "1")
            .output()
            .unwrap()
    }

    fn bind(&self, name: &str, content: &str) -> PathBuf {
        let path = self.downloads.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn combined(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn current_year() -> i32 {
    chrono::Local::now().year()
}

fn set_mtime(path: &Path, seconds: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
        .unwrap();
}

#[test]
fn scan_resume_por_categoria() {
    let env = Env::new();
    env.bind("factura.pdf", "pdf");
    env.bind("setup.exe", "exe");

    let output = env.run(&["scan", env.downloads.to_str().unwrap()]);

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("documentos"));
    assert!(text.contains("ejecutables"));
}

#[test]
fn organize_dry_run_no_mueve_nada() {
    let env = Env::new();
    let pdf = env.bind("factura.pdf", "pdf");

    let output = env.run(&["organize"]);

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("factura.pdf"));
    assert!(text.contains("Dry-run"));
    assert!(pdf.exists());
    assert!(!env.downloads.join("Clasificado").exists());
}

#[test]
fn organize_avisa_reglas_invalidas_y_usa_defaults() {
    let env = Env::new();
    fs::create_dir_all(&env.data).unwrap();
    fs::write(env.data.join("rules.yaml"), "categorias: [\"typo\"]\n").unwrap();
    env.bind("factura.pdf", "pdf");

    let output = env.run(&["organize"]);

    assert!(output.status.success(), "{}", combined(&output));
    assert!(combined(&output).contains("reglas inválidas"));
    assert!(stdout(&output).contains("documentos"));
}

#[test]
fn organize_apply_y_undo() {
    let env = Env::new();
    let pdf = env.bind("factura.pdf", "pdf");

    let output = env.run(&["organize", "--apply"]);
    assert!(output.status.success(), "{}", stdout(&output));
    assert!(stdout(&output).contains("Operación 1"));

    let destination = env
        .downloads
        .join("Clasificado")
        .join("documentos")
        .join(current_year().to_string())
        .join("factura.pdf");
    assert!(destination.exists());
    assert!(!pdf.exists());

    let undo = env.run(&["undo", "1"]);
    assert!(undo.status.success(), "{}", stdout(&undo));
    assert!(pdf.exists());
    assert!(!destination.exists());
}

#[test]
fn organize_manda_doble_extension_a_sospechosos() {
    let env = Env::new();
    env.bind("factura.pdf.exe", "trampa");

    let output = env.run(&["organize", "--apply"]);

    assert!(output.status.success());
    assert!(
        env.downloads
            .join("Revisar")
            .join("Sospechosos")
            .join("factura.pdf.exe")
            .exists()
    );
    assert!(!env.downloads.join("Clasificado").exists());
}

#[test]
fn organize_ignora_temporales() {
    let env = Env::new();
    let partial = env.bind("video.mp4.crdownload", "a medias");

    let output = env.run(&["organize"]);

    assert!(output.status.success());
    assert!(stdout(&output).contains("omitidos"));
    assert!(partial.exists());
}

#[test]
fn organize_manda_el_duplicado_a_revisar() {
    let env = Env::new();
    let older = env.bind("copia-a.txt", "mismo contenido");
    env.bind("copia-b.txt", "mismo contenido");
    set_mtime(&older, 1_714_521_600);

    let output = env.run(&["organize", "--apply"]);

    assert!(output.status.success(), "{}", stdout(&output));
    assert!(
        env.downloads
            .join("Clasificado")
            .join("documentos")
            .join("2024")
            .join("copia-a.txt")
            .exists()
    );
    assert!(
        env.downloads
            .join("Revisar")
            .join("Duplicados")
            .join("copia-b.txt")
            .exists()
    );
    assert!(stdout(&output).contains("duplicado de"));
}

#[test]
fn organize_skip_destination_no_compara_con_lo_clasificado() {
    let env = Env::new();
    let archived = env
        .downloads
        .join("Clasificado")
        .join("documentos")
        .join("1999")
        .join("factura.pdf");
    fs::create_dir_all(archived.parent().unwrap()).unwrap();
    fs::write(&archived, "pdf").unwrap();
    env.bind("factura.pdf", "pdf");

    let output = env.run(&["organize", "--skip-destination", "--apply"]);

    assert!(output.status.success(), "{}", stdout(&output));
    assert!(
        env.downloads
            .join("Clasificado")
            .join("documentos")
            .join(current_year().to_string())
            .join("factura.pdf")
            .exists()
    );
    assert!(!env.downloads.join("Revisar").join("Duplicados").exists());
}

#[test]
fn organize_recursive_incluye_subcarpetas() {
    let env = Env::new();
    let sub = env.downloads.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("adentro.txt"), "x").unwrap();

    let dry = env.run(&["organize"]);
    assert!(dry.status.success());
    assert!(sub.join("adentro.txt").exists());

    let output = env.run(&["organize", "--recursive", "--apply"]);
    assert!(output.status.success(), "{}", stdout(&output));
    assert!(!sub.join("adentro.txt").exists());
}

#[test]
fn organize_rechaza_archivo_fuera_de_la_raiz() {
    let env = Env::new();
    let outside = env.data.join("afuera.txt");
    fs::create_dir_all(&env.data).unwrap();
    fs::write(&outside, "x").unwrap();

    let output = env.run(&["organize", outside.to_str().unwrap()]);

    assert!(!output.status.success());
    assert!(stdout(&output).contains("fuera_de_raiz"));
    assert!(outside.exists());
}

#[test]
fn organize_rechaza_una_ruta_ya_clasificada() {
    let env = Env::new();
    let managed = env.downloads.join("Clasificado").join("x.txt");
    fs::create_dir_all(managed.parent().unwrap()).unwrap();
    fs::write(&managed, "x").unwrap();

    let output = env.run(&["organize", managed.to_str().unwrap()]);

    assert!(!output.status.success());
    assert!(combined(&output).contains("ya está dentro"));
    assert!(managed.exists());
}

#[test]
fn organize_sin_archivos() {
    let env = Env::new();

    let output = env.run(&["organize", "--apply"]);

    assert!(output.status.success());
    assert!(stdout(&output).contains("No hay archivos"));
}

#[test]
fn undo_inexistente_falla() {
    let env = Env::new();

    let output = env.run(&["undo", "99"]);

    assert!(!output.status.success());
    assert!(stdout(&output).contains("No existe la operación 99"));
}

#[test]
fn backup_crea_una_copia_de_la_base() {
    let env = Env::new();
    env.bind("factura.pdf", "pdf");
    let apply = env.run(&["organize", "--apply"]);
    assert!(apply.status.success(), "{}", combined(&apply));

    let output = env.run(&["backup"]);
    assert!(output.status.success(), "{}", combined(&output));
    assert!(env.data.join("backups").is_dir());
    let backup = fs::read_dir(env.data.join("backups"))
        .unwrap()
        .flatten()
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "db"))
        .expect("backup .db");
    assert!(backup.metadata().unwrap().len() > 0);
}

#[test]
fn restore_vuelve_al_estado_del_backup() {
    let env = Env::new();
    env.bind("uno.pdf", "uno");
    assert!(env.run(&["organize", "--apply"]).status.success());
    assert!(env.run(&["backup"]).status.success());
    let backup = fs::read_dir(env.data.join("backups"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "db"))
        .unwrap();
    env.bind("dos.pdf", "dos");
    assert!(env.run(&["organize", "--apply"]).status.success());

    let denied = env.run(&["restore", "--from", backup.to_str().unwrap()]);
    assert!(!denied.status.success());

    let restored = env.run(&["restore", "--from", backup.to_str().unwrap(), "--confirm"]);
    assert!(restored.status.success(), "{}", combined(&restored));
    let missing = env.run(&["undo", "2"]);
    assert!(!missing.status.success());
    let first = env.run(&["undo", "1"]);
    assert!(first.status.success(), "{}", combined(&first));
}

#[test]
fn unpack_extrae_zip_en_directorio_nuevo() {
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    let env = Env::new();
    let archive = env.downloads.join("paquete.zip");
    let file = fs::File::create(&archive).unwrap();
    let mut zip = ZipWriter::new(file);
    zip.start_file("docs/hola.txt", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"hola").unwrap();
    zip.finish().unwrap();
    let output = env.data.join("salida");

    let result = env.run(&[
        "unpack",
        archive.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ]);

    assert!(result.status.success(), "{}", combined(&result));
    assert_eq!(fs::read(output.join("docs/hola.txt")).unwrap(), b"hola");
}

#[test]
fn unpack_extrae_7z_en_directorio_nuevo() {
    let env = Env::new();
    let archive = env.downloads.join("paquete.7z");
    common::create_7z(&archive, &[("docs/hola.txt", b"hola 7z")]);
    let output = env.data.join("salida-7z");

    let result = env.run(&[
        "unpack",
        archive.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ]);

    assert!(result.status.success(), "{}", combined(&result));
    assert_eq!(fs::read(output.join("docs/hola.txt")).unwrap(), b"hola 7z");
}

#[test]
fn unpack_extrae_rar_en_directorio_nuevo() {
    let env = Env::new();
    let archive = env.downloads.join("paquete.rar");
    common::create_rar5(&archive, "docs/hola.txt", b"hola rar");
    let output = env.data.join("salida-rar");

    let result = env.run(&[
        "unpack",
        archive.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ]);

    assert!(result.status.success(), "{}", combined(&result));
    assert_eq!(fs::read(output.join("docs/hola.txt")).unwrap(), b"hola rar");
}

#[test]
fn organize_apply_extrae_7z_si_esta_habilitado() {
    let env = Env::new();
    let archive = env.downloads.join("paquete.7z");
    common::create_7z(&archive, &[("docs/hola.txt", b"hola organize")]);

    let result = env.run(&["organize", env.downloads.to_str().unwrap(), "--apply"]);

    assert!(result.status.success(), "{}", combined(&result));
    assert!(!archive.exists());
    let extracted = env
        .downloads
        .join("Clasificado")
        .join("comprimidos")
        .join(current_year().to_string())
        .join("paquete")
        .join("docs")
        .join("hola.txt");
    assert_eq!(fs::read(extracted).unwrap(), b"hola organize");
}

#[test]
fn watch_once_extrae_zip_si_esta_habilitado() {
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    let env = Env::new();
    let archive = env.downloads.join("paquete.zip");
    let file = fs::File::create(&archive).unwrap();
    let mut zip = ZipWriter::new(file);
    zip.start_file("hola.txt", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"hola").unwrap();
    zip.finish().unwrap();

    let output = env.run(&[
        "watch",
        "--once",
        "--stable-seconds",
        "0",
        "--tick-seconds",
        "1",
    ]);

    assert!(output.status.success(), "{}", combined(&output));
    assert!(!archive.exists());
    let extracted = env
        .downloads
        .join("Clasificado")
        .join("comprimidos")
        .join(current_year().to_string())
        .join("paquete")
        .join("hola.txt");
    assert_eq!(fs::read(extracted).unwrap(), b"hola");
}

#[test]
fn watch_once_extrae_7z_si_esta_habilitado() {
    let env = Env::new();
    let archive = env.downloads.join("paquete.7z");
    common::create_7z(&archive, &[("hola.txt", b"hola 7z")]);

    let output = env.run(&[
        "watch",
        "--once",
        "--stable-seconds",
        "0",
        "--tick-seconds",
        "1",
    ]);

    assert!(output.status.success(), "{}", combined(&output));
    assert!(!archive.exists());
    let extracted = env
        .downloads
        .join("Clasificado")
        .join("comprimidos")
        .join(current_year().to_string())
        .join("paquete")
        .join("hola.txt");
    assert_eq!(fs::read(extracted).unwrap(), b"hola 7z");
}

#[test]
fn quarantine_purge_requiere_confirmacion_y_borra_solo_viejo() {
    let env = Env::new();
    let batch = env.data.join("quarantine").join("batch-1");
    fs::create_dir_all(&batch).unwrap();
    let old = batch.join("viejo.bin");
    let new = batch.join("nuevo.bin");
    fs::write(&old, vec![1_u8; 16]).unwrap();
    fs::write(&new, vec![2_u8; 8]).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&old).unwrap();
    file.set_times(
        fs::FileTimes::new()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(40 * 86_400)),
    )
    .unwrap();

    let denied = env.run(&["quarantine-purge"]);
    assert!(!denied.status.success());
    assert!(combined(&denied).contains("--confirm"));
    assert!(old.exists());

    let output = env.run(&["quarantine-purge", "--confirm"]);
    assert!(output.status.success(), "{}", combined(&output));
    assert!(!old.exists());
    assert!(new.exists());
}

#[test]
fn watch_once_con_estabilidad_cero_mueve() {
    let env = Env::new();
    let pdf = env.bind("factura.pdf", "pdf");

    let output = env.run(&[
        "watch",
        "--once",
        "--stable-seconds",
        "0",
        "--tick-seconds",
        "1",
    ]);

    assert!(output.status.success(), "{}", combined(&output));
    assert!(!pdf.exists());
    assert!(
        env.downloads
            .join("Clasificado")
            .join("documentos")
            .join(current_year().to_string())
            .join("factura.pdf")
            .exists()
    );
}

#[test]
fn watch_no_puede_correr_dos_veces() {
    use std::process::Stdio;

    let env = Env::new();
    let mut first = Command::new(env!("CARGO_BIN_EXE_filekeeper"))
        .args(["watch", "--tick-seconds", "1"])
        .env("FILEKEEPER_DATA_DIR", &env.data)
        .env("FILEKEEPER_DB_PATH", env.data.join("fk.db"))
        .env("FILEKEEPER_DOWNLOADS_ROOT", &env.downloads)
        .env("FILEKEEPER_RULES_PATH", env.data.join("rules.yaml"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));

    let second = env.run(&["watch", "--once", "--stable-seconds", "0"]);

    first.kill().unwrap();
    first.wait().unwrap();

    assert!(!second.status.success());
    assert!(combined(&second).contains("Ya hay un watcher"));
}
