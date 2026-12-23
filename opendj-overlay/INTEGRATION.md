# Integración Real en `openwave-studio/opendj` (Fase 4)

Esta carpeta contiene el *overlay* fino para integrar el copiloto como pestaña nativa (`Copilot`) dentro del `SidePanel` de [`openwave-studio/opendj`](https://github.com/openwave-studio/opendj), manteniendo el **90% del código desacoplado** en este repositorio.

## Regla de oro (Audio Thread Intocable)
- `copilot_bridge::CopilotEngine` **nunca** se invoca desde el callback de audio.
- El estado del deck maestro (`DeckState`) se lee desde el loop de UI de `crates/app/src/main.rs` mediante `Decks::master_state(...)` (throttled a 20 Hz / 50 ms) y `update_deck_state(...)` corre en el hilo de UI en `< 1 ms`.

## Pasos de integración en `openwave-studio/opendj`

1. **Añadir dependencias de path** en `crates/app/Cargo.toml` de tu checkout local de `openDJ` (ambos usan `rusqlite 0.40.2`):
   ```toml
   copilot-core = { path = "../../../dj-copilot-rust/crates/copilot-core" }
   copilot-store = { path = "../../../dj-copilot-rust/crates/copilot-store" }
   copilot-bridge = { path = "../../../dj-copilot-rust/crates/copilot-bridge" }
   ```

2. **Añadir la pestaña Slint** [`ui/copilot_panel.slint`](ui/copilot_panel.slint) en `crates/app/ui/copilot_panel.slint`:
   - Exporta `CopilotTrackItem`, `CopilotUi` (global) y `CopilotPanel` usando los tokens de `Theme` y `ScrollView` nativos de `openDJ`.
   - En `crates/app/ui/library_side.slint`, importar `CopilotPanel` y renderizar `if tab == 12: CopilotPanel { ... }`.
   - En `crates/app/ui/main.slint`, exportar `export { CopilotUi, CopilotTrackItem } from "copilot_panel.slint";`.
   - En `crates/app/src/browser/side_tabs.rs`, registrar la pestaña `12` (`"Copilot"`).

3. **Conectar controlador de UI** (`crates/app/src/copilot.rs`):
   - `CopilotUi.mode-changed(mode)` -> llama `engine.set_energy_mode(...)` y refresca el snapshot.
   - `CopilotUi.load-track(track_id, path)` -> llama `browser.load_file_to_free_deck(path)` y registra `FeedbackAction::Accepted`.
   - `CopilotUi.dismiss-track(track_id)` -> registra `FeedbackAction::Dismissed` y recalcula el Top 3.
   - `CopilotUi.reload-db()` -> recarga `copilot.db` en caliente tras indexar música nueva.
   - La ruta de la base de datos se resuelve por `COPILOT_DB`, `<config_dir>/copilot.db` o `../dj-copilot-rust/copilot.db`.

4. **Compilar (con `-j1` por el tamaño del crate `opendj-ui`):**
   ```bash
   cargo check -p opendj-ui -j1
   cargo check -p opendj --tests -j1
   ```

## Alternativa sin recompilar `openDJ` (Bridge HTTP)
Si quieres probar o construir una UI externa (web/overlay) sin tocar el código de `openDJ`, levanta el bridge local:

```bash
cargo run -p copilot-cli -- serve --bind 127.0.0.1:7878
```

Endpoints disponibles:
- `GET /health`
- `GET /api/v1/state`
- `POST /api/v1/deck` (envía `DeckState`, devuelve `CopilotSnapshot`)
- `POST /api/v1/mode` (`{"energy_mode":"build"}`)
- `POST /api/v1/feedback` (`{"from_track_id":1,"suggested_id":2,"action":"accepted"}`)
- `POST /api/v1/transition`
- `POST /api/v1/reload`
