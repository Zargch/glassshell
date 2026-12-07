// Idioma de la interfaz: espanol si Windows esta en espanol, ingles en cualquier otro caso.
use std::sync::OnceLock;

static SPANISH: OnceLock<bool> = OnceLock::new();

pub fn spanish() -> bool {
    *SPANISH.get_or_init(|| {
        let lang = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        (lang & 0x3FF) == 0x0A // LANG_SPANISH
    })
}

/// Elige el texto segun el idioma: `t("Salir", "Quit")`.
pub fn t(es: &'static str, en: &'static str) -> &'static str {
    if spanish() { es } else { en }
}

/// Igual que `t`, para textos con formato: `tf(format!(..), format!(..))`.
pub fn tf(es: String, en: String) -> String {
    if spanish() { es } else { en }
}
