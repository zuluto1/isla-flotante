use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Configuración persistente de la isla en `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Posición X del centro de la isla relativa al área del monitor (en píxeles físicos).
    /// `None` significa centrada horizontalmente.
    pub offset_x: Option<i32>,
    /// Margen superior desde el borde del monitor (en píxeles físicos, escalado si es None).
    pub offset_y: i32,
    /// Índice aproximado o nombre del dispositivo del monitor (ej. `\\.\DISPLAY1`).
    pub monitor_name: Option<String>,
    /// Ocultar automáticamente cuando haya juegos/videos en pantalla completa.
    pub auto_hide_fullscreen: bool,
    /// Retardo antes de colapsar tras sacar el mouse (ms).
    pub collapse_delay_ms: u32,
    /// Dimensiones lógicas (DIPs) de la píldora colapsada.
    pub collapsed_width: f32,
    pub collapsed_height: f32,
    /// Dimensiones lógicas (DIPs) de la píldora expandida.
    pub expanded_width: f32,
    pub expanded_height: f32,
    /// Formato de reloj: `true` = 24h, `false` = 12h (AM/PM).
    pub clock_24h: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            offset_x: None,
            offset_y: 6,
            monitor_name: None,
            auto_hide_fullscreen: true,
            collapse_delay_ms: 160,
            collapsed_width: 168.0,
            collapsed_height: 28.0,
            expanded_width: 352.0,
            expanded_height: 172.0,
            clock_24h: true,
        }
    }
}

impl Config {
    /// Migra dimensiones por defecto anteriores al tamaño compacto sin perder la posición guardada.
    pub fn migrate_legacy_defaults(&mut self) {
        let legacy_collapsed =
            (self.collapsed_width - 210.0).abs() < 0.5 && (self.collapsed_height - 36.0).abs() < 0.5;
        let legacy_expanded = (self.expanded_width - 420.0).abs() < 0.5
            && ((self.expanded_height - 188.0).abs() < 0.5
                || (self.expanded_height - 224.0).abs() < 0.5);
        if legacy_collapsed || legacy_expanded {
            let def = Self::default();
            if legacy_collapsed {
                self.collapsed_width = def.collapsed_width;
                self.collapsed_height = def.collapsed_height;
            }
            if legacy_expanded {
                self.expanded_width = def.expanded_width;
                self.expanded_height = def.expanded_height;
            }
            if self.offset_y == 8 {
                self.offset_y = def.offset_y;
            }
            let _ = self.save();
        }
    }
    /// Ruta junto al ejecutable o en `%APPDATA%\isla\config.toml`.
    pub fn file_path() -> PathBuf {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let dir = PathBuf::from(appdata).join("isla");
            let _ = fs::create_dir_all(&dir);
            return dir.join("config.toml");
        }
        PathBuf::from("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::file_path();
        match fs::read_to_string(&path) {
            Ok(content) => {
                let mut cfg: Config = toml::from_str(&content).unwrap_or_default();
                cfg.migrate_legacy_defaults();
                cfg
            }
            Err(_) => {
                let cfg = Self::default();
                let _ = cfg.save();
                cfg
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::file_path();
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, serialized)
    }
}
