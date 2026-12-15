//! Části instalátoru, které jdou zkoušet bez práv správce: seznam
//! souborů vydání s otisky a jejich zápis na disk. Binárka má manifest
//! s `requireAdministrator`, takže ji `cargo test` spustit neumí.

pub mod vydani;
pub mod zapis;
