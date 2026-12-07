//! Integración Docker solo lectura para Limpieza.
//!
//! Solo consulta `docker system df`; no pruna, no borra imágenes, contenedores,
//! caché ni volúmenes. Si Docker no está disponible, el escaneo sigue.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, Default)]
pub struct DockerReport {
    pub requested: bool,
    pub available: bool,
    pub error: Option<String>,
    pub items: Vec<DockerItem>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DockerItem {
    pub kind: String,
    pub total: String,
    pub active: String,
    pub size: String,
    pub reclaimable: String,
}

impl DockerReport {
    fn unavailable(error: impl Into<String>) -> Self {
        Self {
            requested: true,
            available: false,
            error: Some(error.into()),
            items: Vec::new(),
            warning: None,
        }
    }
}

pub fn inspect() -> DockerReport {
    inspect_with(Path::new("docker"))
}

pub fn inspect_with(program: &Path) -> DockerReport {
    let output = match run(program, &["system", "df", "--format", "{{json .}}"]) {
        Ok(output) => output,
        Err(error) => return DockerReport::unavailable(error),
    };
    report_from_output(&output)
}

fn report_from_output(output: &str) -> DockerReport {
    let items = parse_df(output);
    let warning = has_volumes(&items).then(|| {
        "Los volúmenes Docker son solo lectura en este reporte; no se ofrecen para borrar."
            .to_string()
    });
    DockerReport {
        requested: true,
        available: true,
        error: None,
        items,
        warning,
    }
}

fn has_volumes(items: &[DockerItem]) -> bool {
    items
        .iter()
        .any(|item| item.kind.to_ascii_lowercase().contains("volume"))
}

fn run(program: &Path, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Docker no está instalado o no está en PATH: {error}"))?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let output = child
                    .wait_with_output()
                    .map_err(|error| format!("Docker: {error}"))?;
                if !status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                    return Err(if stderr.is_empty() {
                        "docker system df falló".into()
                    } else {
                        stderr
                    });
                }
                return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Docker no respondió en 8 segundos".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("Docker: {error}")),
        }
    }
}

pub fn parse_df(output: &str) -> Vec<DockerItem> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter_map(|value| {
            let kind = value.get("Type")?.as_str()?.to_string();
            let text = |key: &str| {
                value
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("—")
                    .to_string()
            };
            Some(DockerItem {
                kind,
                total: text("TotalCount"),
                active: text("Active"),
                size: text("Size"),
                reclaimable: text("Reclaimable"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_la_salida_json_de_docker() {
        let output = concat!(
            "{\"Type\":\"Images\",\"TotalCount\":\"5\",\"Active\":\"1\",\"Size\":\"2GB\",\"Reclaimable\":\"1GB\"}\n",
            "{\"Type\":\"Local Volumes\",\"TotalCount\":\"2\",\"Active\":\"1\",\"Size\":\"100MB\",\"Reclaimable\":\"50MB\"}\n"
        );

        let items = parse_df(output);

        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, "Images");
        assert_eq!(items[0].reclaimable, "1GB");
        assert_eq!(items[1].kind, "Local Volumes");
    }

    #[test]
    fn advierte_si_hay_volumenes_locales() {
        let output = concat!(
            "{\"Type\":\"Images\",\"TotalCount\":\"5\",\"Active\":\"1\",\"Size\":\"2GB\",\"Reclaimable\":\"1GB\"}\n",
            "{\"Type\":\"Local Volumes\",\"TotalCount\":\"2\",\"Active\":\"1\",\"Size\":\"100MB\",\"Reclaimable\":\"50MB\"}\n"
        );

        let report = report_from_output(output);

        assert!(report.warning.is_some());
        assert!(has_volumes(&report.items));
    }

    #[test]
    fn ignora_lineas_invalidas() {
        let items = parse_df("no es json\n{\"Type\":\"Build Cache\",\"Size\":\"10MB\"}\n");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "Build Cache");
        assert_eq!(items[0].total, "—");
    }

    #[test]
    fn docker_ausente_degrada_sin_fallar() {
        let missing = Path::new("docker-que-no-existe-filekeeper");
        let report = inspect_with(missing);
        assert!(!report.available);
        assert!(report.error.is_some());
        assert!(report.items.is_empty());
    }
}
