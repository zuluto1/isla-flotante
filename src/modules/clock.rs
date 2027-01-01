//! Módulo de reloj nativo con hora local de Windows (`GetLocalTime`).
//!
//! Cero dependencias externas y actualización orientada a eventos:
//! - En vista `Hora`: actualiza cada segundo.
//! - En píldora colapsada (sin música): solo redibuja cuando cambia el minuto.

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::IslandModule;

const DAYS_ES: [&str; 7] = [
    "Domingo",
    "Lunes",
    "Martes",
    "Miércoles",
    "Jueves",
    "Viernes",
    "Sábado",
];

const MONTHS_ES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockModule {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

impl Default for ClockModule {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockModule {
    pub fn new() -> Self {
        let mut c = Self {
            year: 0,
            month: 1,
            day_of_week: 0,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        };
        c.refresh();
        c
    }

    /// Actualiza desde `GetLocalTime`. Devuelve `(cambio_segundo, cambio_minuto)`.
    pub fn refresh(&mut self) -> (bool, bool) {
        let st = unsafe { GetLocalTime() };
        let prev = *self;
        self.year = st.wYear;
        self.month = st.wMonth;
        self.day_of_week = st.wDayOfWeek;
        self.day = st.wDay;
        self.hour = st.wHour;
        self.minute = st.wMinute;
        self.second = st.wSecond;

        let min_changed = self.hour != prev.hour
            || self.minute != prev.minute
            || self.day != prev.day
            || self.month != prev.month
            || self.year != prev.year;
        let sec_changed = min_changed || self.second != prev.second;
        (sec_changed, min_changed)
    }

    pub fn format_short(&self, use_24h: bool) -> String {
        if use_24h {
            format!("{:02}:{:02}", self.hour, self.minute)
        } else {
            let (h12, suffix) = to_12h(self.hour);
            format!("{}:{:02} {}", h12, self.minute, suffix)
        }
    }

    /// Devuelve `(hora_hh_mm, sufijo_segundos_o_ampm)` para renderizar con acento morado.
    pub fn format_full(&self, use_24h: bool) -> (String, String) {
        if use_24h {
            (
                format!("{:02}:{:02}", self.hour, self.minute),
                format!(":{:02}", self.second),
            )
        } else {
            let (h12, suffix) = to_12h(self.hour);
            (
                format!("{}:{:02}", h12, self.minute),
                format!(":{:02} {}", self.second, suffix),
            )
        }
    }

    pub fn format_date_es(&self) -> String {
        let dow = DAYS_ES.get(self.day_of_week as usize).copied().unwrap_or("");
        let mon = MONTHS_ES
            .get((self.month as usize).saturating_sub(1))
            .copied()
            .unwrap_or("");
        format!("{}, {} de {} de {}", dow, self.day, mon, self.year)
    }
}

impl IslandModule for ClockModule {
    fn id(&self) -> &'static str {
        "clock"
    }

    fn title(&self) -> &'static str {
        "Hora"
    }

    fn collapsed_summary(&self) -> String {
        self.format_short(true)
    }
}

fn to_12h(hour: u16) -> (u16, &'static str) {
    match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    }
}
