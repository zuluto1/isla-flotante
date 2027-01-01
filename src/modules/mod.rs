//! Módulos enchufables de la isla flotante.

pub mod audio;
pub mod clock;
pub mod media;
pub mod sysmon;

/// Pestañas disponibles en la vista expandida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Media,
    Audio,
    System,
    Clock,
}

impl ActiveTab {
    pub const ALL: [ActiveTab; 4] = [
        ActiveTab::Media,
        ActiveTab::Audio,
        ActiveTab::System,
        ActiveTab::Clock,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ActiveTab::Media => "Media",
            ActiveTab::Audio => "Audio",
            ActiveTab::System => "Sistema",
            ActiveTab::Clock => "Hora",
        }
    }
}

/// Contrato base para módulos de la isla.
#[allow(dead_code)]
pub trait IslandModule {
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;
    /// Resumen corto para la píldora colapsada.
    fn collapsed_summary(&self) -> String;
}
