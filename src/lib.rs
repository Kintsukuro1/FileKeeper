//! Núcleo de FileKeeper: inventario, reglas, hashing y duplicados.
//!
//! Nada de este crate mueve ni borra archivos todavía. `safe_ops` y el journal
//! vienen en la siguiente etapa del port, con los tests de Python como contrato.

pub mod api;
pub mod config;
pub mod core;
pub mod modules;
