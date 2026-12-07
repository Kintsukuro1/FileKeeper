//! Clasificación por extensión y marcas de riesgo.
//!
//! Las reglas viven en YAML (`data/rules.yaml`). Si el archivo no existe se usan
//! los defaults; si es inválido, se rechaza con un error claro: es configuración
//! del usuario, no algo para ignorar en silencio.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const KNOWN_FLAGS: &[&str] = &["ejecutable", "doble_extension", "macro"];
pub const DEFAULT_RULES_PATH: &str = "data/rules.yaml";

const DECOY_CATEGORIES: &[&str] = &["documentos", "imagenes", "video", "audio", "comprimidos"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flag {
    Executable,
    DoubleExtension,
    Macro,
}

impl Flag {
    pub fn as_str(self) -> &'static str {
        match self {
            Flag::Executable => "ejecutable",
            Flag::DoubleExtension => "doble_extension",
            Flag::Macro => "macro",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub category: String,
    pub reason: String,
    pub flags: Vec<Flag>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default = "default_categories")]
    pub categories: BTreeMap<String, Vec<String>>,
    #[serde(default = "default_executables")]
    pub executables: Vec<String>,
    #[serde(default = "default_macros")]
    pub macros: Vec<String>,
    #[serde(default = "default_suspicious_flags")]
    pub suspicious_flags: Vec<String>,
    #[serde(default = "default_ignored_suffixes")]
    pub ignored_suffixes: Vec<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            categories: default_categories(),
            executables: default_executables(),
            macros: default_macros(),
            suspicious_flags: default_suspicious_flags(),
            ignored_suffixes: default_ignored_suffixes(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RulesError {
    #[error("No se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("YAML inválido en {path}: {source}")]
    Yaml {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("YAML inválido: {0}")]
    YamlText(#[from] serde_yaml::Error),
    #[error("Regla inválida: {0}")]
    Invalid(String),
}

pub fn parse_rules(text: &str) -> Result<Rules, RulesError> {
    let rules: Rules = serde_yaml::from_str(text).map_err(RulesError::YamlText)?;
    rules.validate()?;
    Ok(rules)
}

/// Valida, respalda el archivo anterior y escribe las reglas de forma atómica.
pub fn save_rules(path: &Path, text: &str) -> Result<Rules, RulesError> {
    let rules = parse_rules(text)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|source| RulesError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if path.exists() {
        fs::copy(path, path.with_extension("yaml.bak")).map_err(|source| RulesError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|source| RulesError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|source| RulesError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    tmp.persist(path).map_err(|error| RulesError::Io {
        path: path.to_path_buf(),
        source: error.error,
    })?;
    Ok(rules)
}

pub fn load_rules(path: &Path) -> Result<Rules, RulesError> {
    if !path.exists() {
        return Ok(Rules::default());
    }
    let text = fs::read_to_string(path).map_err(|source| RulesError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let rules: Rules = serde_yaml::from_str(&text).map_err(|source| RulesError::Yaml {
        path: path.to_path_buf(),
        source,
    })?;
    rules.validate()?;
    Ok(rules)
}

impl Rules {
    pub fn validate(&self) -> Result<(), RulesError> {
        let mut seen = HashSet::new();
        for (category, extensions) in &self.categories {
            if category.trim().is_empty() {
                return Err(RulesError::Invalid("categoría sin nombre".into()));
            }
            for extension in extensions {
                validate_extension(extension, "categoría")?;
                if !seen.insert(extension.clone()) {
                    return Err(RulesError::Invalid(format!(
                        "extensión repetida: {extension}"
                    )));
                }
            }
        }
        for extension in self.executables.iter().chain(self.macros.iter()) {
            validate_extension(extension, "marca")?;
        }
        for flag in &self.suspicious_flags {
            if !KNOWN_FLAGS.contains(&flag.as_str()) {
                return Err(RulesError::Invalid(format!(
                    "marca sospechosa desconocida: {flag}"
                )));
            }
        }
        for suffix in &self.ignored_suffixes {
            validate_extension(suffix, "temporal")?;
        }
        Ok(())
    }
}

fn validate_extension(extension: &str, kind: &str) -> Result<(), RulesError> {
    if !extension.starts_with('.') || extension.len() < 2 {
        return Err(RulesError::Invalid(format!(
            "{kind}: extensión inválida '{extension}'"
        )));
    }
    if extension != extension.to_lowercase() {
        return Err(RulesError::Invalid(format!(
            "{kind}: extensión con mayúsculas '{extension}'"
        )));
    }
    Ok(())
}

pub fn classify(path: &Path, rules: &Rules) -> Classification {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let suffixes = suffixes(name);
    let extension = suffixes.last().cloned().unwrap_or_default();

    let category = rules
        .categories
        .iter()
        .find(|(_, extensions)| extensions.iter().any(|item| item == &extension))
        .map(|(category, _)| category.clone())
        .unwrap_or_else(|| "otros".to_string());

    let mut reason = if extension.is_empty() {
        "extensión (sin extensión)".to_string()
    } else {
        format!("extensión {extension}")
    };
    let mut category = category;
    if category == "otros" {
        if let Some((detected, mime)) = inferred_category(path, rules) {
            category = detected.to_string();
            reason = format!("MIME {mime}");
        }
    }

    let mut flags = Vec::new();
    if rules.executables.iter().any(|item| item == &extension) {
        flags.push(Flag::Executable);
    }
    if suffixes.len() >= 2 {
        let previous = &suffixes[suffixes.len() - 2];
        let is_decoy = DECOY_CATEGORIES.iter().any(|category| {
            rules
                .categories
                .get(*category)
                .is_some_and(|extensions| extensions.iter().any(|item| item == previous))
        });
        if is_decoy && rules.executables.iter().any(|item| item == &extension) {
            flags.push(Flag::DoubleExtension);
        }
    }
    if rules.macros.iter().any(|item| item == &extension) {
        flags.push(Flag::Macro);
    }

    if !flags.is_empty() {
        let names: Vec<&str> = flags.iter().map(|flag| flag.as_str()).collect();
        reason.push_str("; marcas: ");
        reason.push_str(&names.join(", "));
    }

    Classification {
        category,
        reason,
        flags,
    }
}

/// Fallback por contenido cuando la extensión no permite clasificar.
fn inferred_category(path: &Path, rules: &Rules) -> Option<(&'static str, String)> {
    let kind = infer::get_from_path(path).ok().flatten()?;
    let mime = kind.mime_type();
    let category = if mime == "application/pdf"
        || mime.starts_with("text/")
        || mime.contains("word")
        || mime.contains("excel")
        || mime.contains("powerpoint")
        || mime.contains("opendocument")
    {
        "documentos"
    } else if mime.starts_with("image/") {
        "imagenes"
    } else if mime.starts_with("video/") {
        "video"
    } else if mime.starts_with("audio/") {
        "audio"
    } else if mime.contains("zip")
        || mime.contains("7z")
        || mime.contains("rar")
        || mime.contains("tar")
        || mime.contains("gzip")
    {
        "comprimidos"
    } else if mime.contains("executable") || mime.contains("msdownload") {
        "ejecutables"
    } else if mime.starts_with("font/") {
        "fuentes"
    } else if mime.contains("iso9660") {
        "discos"
    } else {
        return None;
    };
    rules
        .categories
        .contains_key(category)
        .then(|| (category, mime.to_string()))
}

/// Sufijos en minúsculas, ignorando el punto inicial de archivos ocultos.
fn suffixes(name: &str) -> Vec<String> {
    let lower = name.to_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();
    if parts.len() <= 1 {
        return Vec::new();
    }
    let start = if parts[0].is_empty() {
        if parts.len() == 2 {
            return Vec::new();
        }
        2
    } else {
        1
    };
    parts[start..]
        .iter()
        .map(|part| format!(".{part}"))
        .collect()
}

fn extensions(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn default_categories() -> BTreeMap<String, Vec<String>> {
    let mut categories = BTreeMap::new();
    categories.insert(
        "ejecutables".into(),
        extensions(&[".exe", ".msi", ".msix", ".appx"]),
    );
    categories.insert(
        "documentos".into(),
        extensions(&[
            ".pdf", ".doc", ".docx", ".odt", ".xls", ".xlsx", ".ods", ".ppt", ".pptx", ".odp",
            ".txt", ".md", ".rtf", ".csv", ".docm", ".xlsm", ".pptm", ".dotm", ".xlam",
        ]),
    );
    categories.insert(
        "imagenes".into(),
        extensions(&[
            ".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".tif", ".tiff", ".svg", ".heic",
            ".avif",
        ]),
    );
    categories.insert(
        "video".into(),
        extensions(&[".mp4", ".mkv", ".avi", ".mov", ".wmv", ".webm", ".m4v"]),
    );
    categories.insert(
        "audio".into(),
        extensions(&[".mp3", ".flac", ".wav", ".ogg", ".m4a", ".aac", ".wma"]),
    );
    categories.insert(
        "comprimidos".into(),
        extensions(&[".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".tgz"]),
    );
    categories.insert(
        "codigo".into(),
        extensions(&[
            ".py", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".json", ".yaml", ".yml", ".toml",
            ".ini", ".rs", ".go", ".java", ".kt", ".c", ".cpp", ".h", ".hpp", ".cs", ".rb", ".php",
            ".sql", ".sh", ".ps1",
        ]),
    );
    categories.insert(
        "discos".into(),
        extensions(&[".iso", ".img", ".vhd", ".vhdx"]),
    );
    categories.insert(
        "fuentes".into(),
        extensions(&[".ttf", ".otf", ".woff", ".woff2"]),
    );
    categories
}

fn default_executables() -> Vec<String> {
    extensions(&[
        ".exe", ".msi", ".msix", ".appx", ".bat", ".cmd", ".com", ".scr", ".pif", ".vbs", ".vbe",
        ".js", ".jse", ".wsf", ".wsh", ".hta", ".ps1",
    ])
}

fn default_macros() -> Vec<String> {
    extensions(&[".docm", ".xlsm", ".pptm", ".dotm", ".xlam"])
}

fn default_suspicious_flags() -> Vec<String> {
    vec!["doble_extension".into(), "macro".into()]
}

fn default_ignored_suffixes() -> Vec<String> {
    extensions(&[
        ".crdownload",
        ".part",
        ".partial",
        ".tmp",
        ".download",
        ".opdownload",
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn default_rules() -> Rules {
        Rules::default()
    }

    #[test]
    fn clasifica_por_categoria() {
        let rules = default_rules();

        let pdf = classify(Path::new("factura.pdf"), &rules);
        let rare = classify(Path::new("README"), &rules);

        assert_eq!(pdf.category, "documentos");
        assert_eq!(rare.category, "otros");
        assert!(pdf.flags.is_empty());
    }

    #[test]
    fn marca_ejecutable_sin_condenarlo() {
        let rules = default_rules();

        let installer = classify(Path::new("setup.exe"), &rules);

        assert_eq!(installer.category, "ejecutables");
        assert_eq!(installer.flags, vec![Flag::Executable]);
        assert!(
            rules
                .suspicious_flags
                .contains(&"doble_extension".to_string())
        );
    }

    #[test]
    fn detecta_doble_extension() {
        let rules = default_rules();

        let trampa = classify(Path::new("factura.pdf.exe"), &rules);

        assert_eq!(trampa.category, "ejecutables");
        assert_eq!(trampa.flags, vec![Flag::Executable, Flag::DoubleExtension]);
    }

    #[test]
    fn detecta_macro() {
        let rules = default_rules();

        let macro_doc = classify(Path::new("contrato.docm"), &rules);

        assert_eq!(macro_doc.category, "documentos");
        assert_eq!(macro_doc.flags, vec![Flag::Macro]);
    }

    #[test]
    fn clasifica_por_mime_cuando_la_extension_no_alcanza() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archivo.bin");
        std::fs::write(&path, b"%PDF-1.7\ncontenido").unwrap();
        let rules = default_rules();

        let classification = classify(&path, &rules);

        assert_eq!(classification.category, "documentos");
        assert!(classification.reason.contains("MIME"));
    }

    #[test]
    fn entiende_tar_gz_y_ocultos() {
        assert_eq!(suffixes("archive.tar.gz"), vec![".tar", ".gz"]);
        assert_eq!(suffixes(".gitignore"), Vec::<String>::new());
        assert_eq!(suffixes(".env.local"), vec![".local"]);
    }

    #[test]
    fn carga_reglas_yaml_del_usuario() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rules.yaml");
        fs::write(
            &path,
            r#"
categories:
  raros: [".weird"]
executables: [".weird"]
suspicious_flags: ["doble_extension"]
"#,
        )
        .unwrap();

        let rules = load_rules(&path).unwrap();
        let classification = classify(Path::new("a.weird"), &rules);

        assert_eq!(classification.category, "raros");
        assert_eq!(classification.flags, vec![Flag::Executable]);
    }

    #[test]
    fn sin_archivo_usa_defaults() {
        let root = tempfile::tempdir().unwrap();

        let rules = load_rules(&root.path().join("no-existe.yaml")).unwrap();

        assert_eq!(rules.categories.len(), 9);
    }

    #[test]
    fn rechaza_yaml_invalido() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rules.yaml");
        fs::write(&path, "categorias: [\"typo\"]\n").unwrap();

        let error = load_rules(&path).unwrap_err();

        assert!(matches!(error, RulesError::Yaml { .. }));
    }

    #[test]
    fn rechaza_extension_repetida() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rules.yaml");
        fs::write(
            &path,
            r#"
categories:
  uno: [".pdf"]
  dos: [".pdf"]
"#,
        )
        .unwrap();

        let error = load_rules(&path).unwrap_err();

        assert!(matches!(error, RulesError::Invalid(_)));
    }
}
