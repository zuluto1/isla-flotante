# Isla (Windows 11)

Isla flotante compacta y translúcida estilo Dynamic Island escrita en Rust con **`windows` (`0.58`) + Direct3D11 + DXGI Composition + DirectComposition + Direct2D + DirectWrite** (sin WebView, un solo `.exe`, ~0% CPU en reposo).

## Funciones
- **Media**: control multimedia real vía **GSMTC** (Spotify, Brave, Chrome, Edge, VLC…), carátula redondeada decodificada con **WIC**, botones vectoriales `⏮ / ▶⏸ / ⏭` y mini ecualizador morado cuando hay audio reproduciéndose.
- **Audio**: volumen maestro vía **WASAPI** (mute, botones `− / +`, slider morado arrastrable y rueda del mouse sobre la isla) y selector de **salida de audio predeterminada** (`IPolicyConfig`).
- **Sistema**: cuadrícula compacta 2×2 con CPU %, RAM (% y GB), velocidad de red ↓/↑ (contadores de 64 bits) y batería/energía AC. Muestrea cada `1.2s` solo cuando la pestaña está visible.
- **Hora**: reloj local en vivo (`GetLocalTime`) con segundos/AM-PM en morado, fecha en español y toggle **24h / 12h** guardado en `config.toml`. Cuando no suena música, la píldora colapsada muestra la hora actual.
- **Integración Win11**:
  - `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP`.
  - Arrastrable entre monitores con *snap* al centro superior.
  - Auto-ocultado solo en pantalla completa real (sin confundir navegadores maximizados como Brave), configurable desde el menú de la bandeja del sistema.
  - Configuración persistente en `%APPDATA%\isla\config.toml`.

## Compilar y ejecutar
```powershell
cargo build --release --offline
.\target\release\isla.exe
```
