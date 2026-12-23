# Integración Mínima en `openwave-studio/opendj` (Fase 4)

Esta carpeta contiene el *overlay* fino para integrar el panel del copiloto en [`openwave-studio/opendj`](https://github.com/openwave-studio/opendj) manteniendo el **90% del código desacoplado** en este repositorio.

## Regla de oro (Audio Thread Intocable)
- `copilot_bridge::CopilotEngine` **nunca** se invoca desde el callback de audio.
- El estado del deck maestro (`DeckState`) se lee desde el timer de UI (~15–30 Hz) o desde el bus de estado de `openDJ`, y `update_deck_state(...)` corre en el hilo de UI/worker en `< 1 ms`.

## Pasos de integración

1. **Añadir dependencias de path** en el `Cargo.toml` de tu checkout local de `openDJ`:
   ```toml
   copilot-core = { path = "../dj-copilot-rust/crates/copilot-core" }
   copilot-store = { path = "../dj-copilot-rust/crates/copilot-store" }
   copilot-bridge = { path = "../dj-copilot-rust/crates/copilot-bridge" }
   ```

2. **Importar el componente Slint** [`ui/copilot_panel.slint`](ui/copilot_panel.slint) en el layout principal de `openDJ` como panel lateral colapsable (`CopilotPanel`).

3. **Conectar callbacks** al iniciar la ventana de Slint:
   - `mode-changed(mode)` -> llama `engine.set_energy_mode(...)` y refresca el snapshot.
   - `load-track(track_id, path)` -> carga `path` en el deck libre de `openDJ` y registra `FeedbackAction::Accepted`.
   - `dismiss-track(track_id)` -> registra `FeedbackAction::Dismissed` y actualiza el Top 3.

4. **Actualizar el snapshot en cada tick de UI (ej. cada 50 ms):**
   - Construir `DeckState` con `track_id`, `position_sec`, `bpm_current`, `key_camelot` e `is_playing`.
   - Llamar `let snap = engine.update_deck_state(deck_state)?;`.
   - Mapear `snap.countdown` (`current_beat_in_bar`, `bars_until_phrase`, progreso al downbeat) y `snap.recommendations` al modelo `VecModel<CopilotTrackItem>` del `CopilotPanel`.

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
