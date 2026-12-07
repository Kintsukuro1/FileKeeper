//! Constructores de archivos de prueba compartidos por los tests de integración.
#![allow(dead_code)]

use std::fs;
use std::path::Path;

fn vint(mut value: u64) -> Vec<u8> {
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

fn header(header_type: u64, type_body: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&vint(header_type));
    body.extend_from_slice(&vint(0));
    body.extend_from_slice(type_body);
    let size = vint(body.len() as u64);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&size);
    hasher.update(&body);
    let mut result = hasher.finalize().to_le_bytes().to_vec();
    result.extend_from_slice(&size);
    result.extend_from_slice(&body);
    result
}

/// Crea un 7z con los archivos indicados.
pub fn create_7z(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    for (name, content) in entries {
        let entry = sevenz_rust2::ArchiveEntry {
            name: (*name).to_string(),
            has_stream: true,
            size: content.len() as u64,
            ..Default::default()
        };
        writer.push_archive_entry(entry, Some(*content)).unwrap();
    }
    writer.finish().unwrap();
}

/// Crea un RAR5 mínimo con un único archivo almacenado (sin comprimir).
pub fn create_rar5(path: &Path, name: &str, content: &[u8]) {
    let mut archive = Vec::new();
    archive.extend_from_slice(&[0x52, 0x61, 0x72, 0x21, 0x1a, 0x07, 0x01, 0x00]);
    archive.extend_from_slice(&header(1, &vint(0)));

    let mut type_body = Vec::new();
    type_body.extend_from_slice(&vint(0x0004));
    type_body.extend_from_slice(&vint(content.len() as u64));
    type_body.extend_from_slice(&vint(0o100644));
    type_body.extend_from_slice(&crc32fast::hash(content).to_le_bytes());
    type_body.extend_from_slice(&vint(0));
    type_body.extend_from_slice(&vint(1));
    type_body.extend_from_slice(&vint(name.len() as u64));
    type_body.extend_from_slice(name.as_bytes());

    let mut file_header = Vec::new();
    file_header.extend_from_slice(&vint(2));
    file_header.extend_from_slice(&vint(0x0002));
    file_header.extend_from_slice(&vint(content.len() as u64));
    file_header.extend_from_slice(&type_body);
    let size = vint(file_header.len() as u64);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&size);
    hasher.update(&file_header);
    archive.extend_from_slice(&hasher.finalize().to_le_bytes());
    archive.extend_from_slice(&size);
    archive.extend_from_slice(&file_header);
    archive.extend_from_slice(content);
    archive.extend_from_slice(&header(5, &vint(0)));
    fs::write(path, archive).unwrap();
}
