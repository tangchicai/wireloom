use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

const BUILTIN_CARS_JSON: &str = include_str!("../data/cars.json");

#[derive(Clone, Debug, Default)]
pub struct CarDbStats {
    pub builtin_count: usize,
    pub custom_count: usize,
    pub total_count: usize,
}

#[derive(Clone, Debug)]
pub struct CarInfo {
    pub ordinal: i32,
    pub name: String,
    pub is_custom: bool,
}

/// Embedded Forza car database (`data/cars.json`) with optional user overrides and driver aliases.
/// Never writes to disk except when the user explicitly modifies a custom car name or alias.
pub struct CarDatabase {
    builtin: HashMap<i32, String>,
    custom_path: Option<PathBuf>,
    custom: RwLock<HashMap<i32, String>>,
    aliases: RwLock<HashMap<String, String>>,
}

impl CarDatabase {
    pub fn load_embedded(custom_path: Option<PathBuf>) -> Self {
        let builtin = parse_int_map(BUILTIN_CARS_JSON);
        let custom = custom_path
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|s| parse_int_map(&s))
            .unwrap_or_default();
        Self {
            builtin,
            custom_path,
            custom: RwLock::new(custom),
            aliases: RwLock::new(HashMap::new()),
        }
    }

    pub fn lookup(&self, ordinal: i32) -> Option<CarInfo> {
        if ordinal <= 0 {
            return None;
        }
        if let Some(name) = self.custom.read().expect("custom cars lock").get(&ordinal) {
            return Some(CarInfo {
                ordinal,
                name: name.clone(),
                is_custom: true,
            });
        }
        self.builtin.get(&ordinal).map(|name| CarInfo {
            ordinal,
            name: name.clone(),
            is_custom: false,
        })
    }

    /// Zero-allocation lookup into a fixed UTF-8 buffer, returning `(bytes_written, is_custom)`.
    pub fn lookup_into(&self, ordinal: i32, dst: &mut [u8]) -> (usize, bool) {
        if ordinal <= 0 || dst.is_empty() {
            return (0, false);
        }
        if let Some(name) = self.custom.read().expect("custom cars lock").get(&ordinal) {
            return (copy_utf8_truncated(name, dst), true);
        }
        if let Some(name) = self.builtin.get(&ordinal) {
            return (copy_utf8_truncated(name, dst), false);
        }
        (0, false)
    }

    pub fn set_custom(&self, ordinal: i32, raw_name: &str) -> Option<CarInfo> {
        if ordinal <= 0 {
            return None;
        }
        let cleaned = normalize_label(raw_name, 80);
        if cleaned.is_empty() {
            return self.remove_custom(ordinal);
        }
        {
            let mut guard = self.custom.write().expect("custom cars lock");
            guard.insert(ordinal, cleaned.clone());
            self.save_custom_locked(&guard);
        }
        Some(CarInfo {
            ordinal,
            name: cleaned,
            is_custom: true,
        })
    }

    pub fn remove_custom(&self, ordinal: i32) -> Option<CarInfo> {
        {
            let mut guard = self.custom.write().expect("custom cars lock");
            if guard.remove(&ordinal).is_some() {
                self.save_custom_locked(&guard);
            }
        }
        self.lookup(ordinal)
    }

    pub fn set_driver_alias(&self, driver_id: &str, raw_alias: &str) -> String {
        let cleaned = normalize_label(raw_alias, 48);
        let mut guard = self.aliases.write().expect("aliases lock");
        if cleaned.is_empty() {
            guard.remove(driver_id);
            driver_id.to_string()
        } else {
            guard.insert(driver_id.to_string(), cleaned.clone());
            cleaned
        }
    }

    pub fn driver_display_name(&self, driver_id: &str, fallback: &str) -> String {
        self.aliases
            .read()
            .expect("aliases lock")
            .get(driver_id)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn stats(&self) -> CarDbStats {
        let custom = self.custom.read().expect("custom cars lock");
        let extra = custom.keys().filter(|k| !self.builtin.contains_key(k)).count();
        CarDbStats {
            builtin_count: self.builtin.len(),
            custom_count: custom.len(),
            total_count: self.builtin.len() + extra,
        }
    }

    fn save_custom_locked(&self, custom: &HashMap<i32, String>) {
        let Some(path) = &self.custom_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let sorted: BTreeMap<String, &str> = custom
            .iter()
            .map(|(k, v)| (k.to_string(), v.as_str()))
            .collect();
        if let Ok(json) = serde_json::to_string_pretty(&sorted) {
            atomic_write(path, json.as_bytes());
        }
    }
}

fn parse_int_map(raw: &str) -> HashMap<i32, String> {
    let parsed: HashMap<String, String> = serde_json::from_str(raw).unwrap_or_default();
    let mut out = HashMap::with_capacity(parsed.len());
    for (k, v) in parsed {
        if let Ok(id) = k.parse::<i32>()
            && id > 0
            && !v.trim().is_empty()
        {
            out.insert(id, v);
        }
    }
    out
}

pub fn normalize_label(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars));
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
        if out.chars().count() >= max_chars {
            break;
        }
    }
    out.trim().to_string()
}

pub fn copy_utf8_truncated(s: &str, dst: &mut [u8]) -> usize {
    if dst.is_empty() {
        return 0;
    }
    let bytes = s.as_bytes();
    if bytes.len() <= dst.len() {
        dst[..bytes.len()].copy_from_slice(bytes);
        return bytes.len();
    }
    let mut end = dst.len();
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    dst[..end].copy_from_slice(&bytes[..end]);
    end
}

fn atomic_write(path: &Path, data: &[u8]) {
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, data).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_cars_db_loads_and_supports_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let db = CarDatabase::load_embedded(Some(dir.path().join("custom_cars.json")));
        assert!(db.stats().builtin_count > 100);
        let gt3 = db.lookup(3781).expect("Porsche 911 GT3 RS should exist");
        assert!(gt3.name.contains("Porsche") || gt3.name.contains("911"));
        assert!(!gt3.is_custom);

        let updated = db.set_custom(3781, "  My   GT3 RS  ").unwrap();
        assert_eq!(updated.name, "My GT3 RS");
        assert!(updated.is_custom);

        let restored = db.remove_custom(3781).unwrap();
        assert!(!restored.is_custom);
    }
}
