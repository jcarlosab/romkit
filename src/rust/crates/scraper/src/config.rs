//! Preferencias persistentes (`scraper_config.json`) con las credenciales cifradas
//! para el usuario de Windows (DPAPI). Mismo formato que `scraper_config.py`, para
//! que la versión Rust lea la configuración de la versión Python y al revés.

use base64::Engine;
use romkit_core::json::{dumps_indent, parse_ordered, Ordered};
use std::path::{Path, PathBuf};

/// `json.dumps(secrets)`: ASCII, con `", "` y `": "` como separadores.
fn dumps_ascii(items: &[(String, String)]) -> String {
    let string = |s: &str| {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{08}' => out.push_str("\\b"),
                '\u{0c}' => out.push_str("\\f"),
                c if (c as u32) < 0x20 || !c.is_ascii() => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let body: Vec<String> = items
        .iter()
        .map(|(k, v)| format!("{}: {}", string(k), string(v)))
        .collect();
    format!("{{{}}}", body.join(", "))
}

#[cfg(windows)]
fn crypt(data: &[u8], decrypt: bool) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // CRYPTPROTECT_UI_FORBIDDEN, como Base.
    let ok = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err("Windows no pudo cifrar o recuperar las credenciales.".into());
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData as _) };
    Ok(bytes)
}

#[cfg(not(windows))]
fn crypt(_data: &[u8], _decrypt: bool) -> Result<Vec<u8>, String> {
    Err("El guardado cifrado de credenciales requiere Windows.".into())
}

/// `ConfigStore` de Base.
pub struct ConfigStore {
    pub path: PathBuf,
    pub warning: String,
    broken: bool,
    previous_credentials: Ordered,
    credentials_unavailable: bool,
}

/// Preferencias (`dict`) y secretos.
pub type Loaded = (Vec<(String, Ordered)>, Vec<(String, Ordered)>);

impl ConfigStore {
    /// Junto al ejecutable (como la versión Python compilada).
    pub fn beside_executable() -> Self {
        let directory = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        Self::new(directory.join("scraper_config.json"))
    }

    pub fn new(path: PathBuf) -> Self {
        ConfigStore {
            path,
            warning: String::new(),
            broken: false,
            previous_credentials: Ordered::Null,
            credentials_unavailable: false,
        }
    }

    pub fn load(&mut self) -> Loaded {
        if !self.path.exists() {
            return (Vec::new(), Vec::new());
        }
        let data = std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| parse_ordered(&text).ok());
        let version_ok = |v: Option<&Ordered>| match v {
            Some(Ordered::Int(1)) | Some(Ordered::Bool(true)) => true,
            Some(Ordered::Float(x)) => *x == 1.0,
            _ => false,
        };
        let preferences = match &data {
            Some(d @ Ordered::Dict(_)) if version_ok(d.get("version")) => {
                match d.get("preferences") {
                    None => Some(Vec::new()),
                    Some(Ordered::Dict(items)) => Some(items.clone()),
                    Some(_) => None,
                }
            }
            _ => None,
        };
        let (Some(data), Some(preferences)) = (data, preferences) else {
            self.broken = true;
            self.warning =
                "No se pudo leer la configuración. Se conservará una copia al guardar.".into();
            return (Vec::new(), Vec::new());
        };
        let credentials = data.get("credentials").cloned().unwrap_or(Ordered::Null);
        self.previous_credentials = credentials.clone();
        let mut secrets = Vec::new();
        if credentials.truthy() {
            let decoded = (|| -> Option<Vec<(String, Ordered)>> {
                if credentials.get("provider") != Some(&Ordered::Str("windows-dpapi".into())) {
                    return None;
                }
                let Some(Ordered::Str(text)) = credentials.get("data") else {
                    return None;
                };
                let blob = base64::engine::general_purpose::STANDARD
                    .decode(text)
                    .ok()?;
                let plain = crypt(&blob, true).ok()?;
                match parse_ordered(std::str::from_utf8(&plain).ok()?).ok()? {
                    Ordered::Dict(items) => Some(items),
                    _ => None,
                }
            })();
            match decoded {
                Some(items) => secrets = items,
                None => {
                    self.credentials_unavailable = true;
                    self.warning = "No se pudieron recuperar las credenciales. Configúralas con este usuario de Windows.".into();
                }
            }
        }
        (preferences, secrets)
    }

    pub fn save(
        &mut self,
        preferences: &[(String, String)],
        secrets: &[(String, String)],
    ) -> Result<(), String> {
        let any_secret = secrets.iter().any(|(_, v)| !v.is_empty());
        let mut credentials = if self.credentials_unavailable && !any_secret {
            self.previous_credentials.clone()
        } else {
            Ordered::Null
        };
        if any_secret {
            let blob = crypt(dumps_ascii(secrets).as_bytes(), false)?;
            credentials = romkit_core::ordered! {
                "provider" => Ordered::Str("windows-dpapi".into()),
                "data" => Ordered::Str(base64::engine::general_purpose::STANDARD.encode(blob)),
            };
            self.credentials_unavailable = false;
        }
        let document = romkit_core::ordered! {
            "version" => Ordered::Int(1),
            "preferences" => Ordered::Dict(preferences.iter().map(|(k, v)| (k.clone(), Ordered::Str(v.clone()))).collect()),
            "credentials" => credentials.clone(),
        };
        let parent = self
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        if self.broken && self.path.exists() {
            let suffix = format!(
                "{:08x}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() ^ d.as_secs() as u32)
                    .unwrap_or(0)
            );
            let name = format!(
                "{}.invalid-{suffix}.bak",
                crate::pypath::file_name(&self.path)
            );
            std::fs::copy(&self.path, self.path.with_file_name(name)).map_err(|e| e.to_string())?;
            self.broken = false;
        }
        crate::export::atomic_write(&self.path, dumps_indent(&document).as_bytes())?;
        self.previous_credentials = credentials;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_and_corrupt_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut store = ConfigStore::new(path.clone());
        let prefs = vec![
            ("roms".to_string(), "G:/ROMs".to_string()),
            ("platform".into(), "Sony PlayStation 2".into()),
        ];
        store.save(&prefs, &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\n  \"version\": 1,\n  \"preferences\": {\n    \"roms\": \"G:/ROMs\",\n    \"platform\": \"Sony PlayStation 2\"\n  },\n  \"credentials\": null\n}"
        );
        let (loaded, secrets) = ConfigStore::new(path.clone()).load();
        assert_eq!(loaded.len(), 2);
        assert!(secrets.is_empty());
        std::fs::write(&path, "broken").unwrap();
        let mut store = ConfigStore::new(path.clone());
        assert!(store.load().0.is_empty() && !store.warning.is_empty());
        store.save(&[], &[]).unwrap();
        let backup = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(".bak"))
            .unwrap();
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "broken");
    }

    #[cfg(windows)]
    #[test]
    fn credentials_are_encrypted_and_can_be_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut store = ConfigStore::new(path.clone());
        let secrets = vec![
            ("steamgriddb".to_string(), "private-api-key".to_string()),
            ("sspassword".into(), "contraseña".into()),
        ];
        store.save(&[], &secrets).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("private-api-key") && !saved.contains("contraseña"));
        let (_, loaded) = ConfigStore::new(path.clone()).load();
        assert_eq!(
            loaded,
            vec![
                (
                    "steamgriddb".to_string(),
                    Ordered::Str("private-api-key".into())
                ),
                ("sspassword".into(), Ordered::Str("contraseña".into()))
            ]
        );
        let mut store = ConfigStore::new(path.clone());
        store.load();
        store.save(&[], &[]).unwrap();
        assert!(ConfigStore::new(path).load().1.is_empty());
        assert_eq!(
            dumps_ascii(&secrets),
            r#"{"steamgriddb": "private-api-key", "sspassword": "contrase\u00f1a"}"#
        );
    }
}
