//! Části instalátoru, které jdou zkoušet bez práv správce: stahování,
//! seznam souborů vydání s otisky a zápis na disk. Binárka má manifest
//! s `requireAdministrator`, takže ji `cargo test` spustit neumí.

pub mod http;
pub mod vydani;
pub mod zapis;
