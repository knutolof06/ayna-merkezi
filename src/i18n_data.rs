//! Çeviri tabloları: İngilizce metin → o dildeki metin. Anahtarlar kaynak koddaki `t("…", "…")` ve
//! `tf("…", "…", …)` çağrılarının İngilizce metniyle harfi harfine aynıdır (`{}` yer tutucuları ve satır
//! sonları korunur). Eksik metni `i18n::tests::every_text_has_a_translation` bulur.

/// 中文（简体）
pub static ZH: &[(&str, &str)] = &[
];

/// हिन्दी
pub static HI: &[(&str, &str)] = &[
];

/// Español
pub static ES: &[(&str, &str)] = &[
];

/// Français
pub static FR: &[(&str, &str)] = &[
];
