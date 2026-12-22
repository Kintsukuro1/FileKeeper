//! FileKeeper: núcleo de inventario, reglas, hashing, duplicados, journal y
//! operaciones seguras. La API y la UI viven en `api` y `frontend/`.

pub mod api;
pub mod config;
pub mod core;
pub mod gui;
pub mod jobs;
pub mod modules;
pub mod tray;
