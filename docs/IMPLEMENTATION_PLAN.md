# Plan de Implementación Completo — v1 (DJ Copilot Rust)

## 1. Objetivo de la v1

Entregar una primera versión usable, medible y demostrable de un **copiloto DJ local en Rust** integrado como panel lateral mínimo en [`openwave-studio/opendj`](https://github.com/openwave-studio/opendj), respaldado por un motor independiente de análisis, scoring y micro-recetas con [`stratum-dsp`](https://github.com/HLLMR/stratum-dsp) y SQLite.

### Alcance incluido (In-Scope)
- Indexación *offline* de una carpeta local de música (MP3, FLAC, WAV, AAC/M4A según soporte de Symphonia).
- Detección de BPM, tonalidad (mapeada a rueda de Camelot), *beat grid* (`beats`, `downbeats`, `bars`), puntuación de confianza y `waveform_overview` (peak, RMS y bandas low/mid/high).
- Segmentación básica de energía/frases por ventanas de compases para proponer puntos de *cue* de salida y entrada.
- Ranking Top 3 de tracks compatibles en `< 5 ms` usando SQLite + filtros en memoria.
- Generador determinista de **micro-recetas de transición** (punto de cue, número de compases, patrón de EQ swap, filtro/FX sugerido).
- Contrato IPC/API local ligero para leer el estado del deck activo y el deck siguiente.
- Panel lateral en Slint dentro de `openwave-studio/opendj` con:
  - Top 3 interactivo (cargar en deck libre).
  - Micro-receta legible de un vistazo.
  - Barra de cuenta regresiva sincronizada al *downbeat* (en compases y beats: `4 · 3 · 2 · 1`).
- Registro de feedback en SQLite (recomendación aceptada/ignorada y par de tracks efectivamente mezclado).

### Fuera de alcance en v1 (Non-Goals)
- **NO** ejecutar LLMs locales o remotos en el flujo en vivo.
- **NO** reescribir el motor de audio de `openDJ` ni modificar mapeos MIDI.
- **NO** incluir separación de stems propia (se reutiliza lo que ya ofrece `openDJ`).
- **NO** soportar streaming en la nube ni sincronización multi-dispositivo.
- **NO** garantizar estabilidad para cabinas profesionales pagadas (hereda el estado beta de `openDJ`, especialmente Windows preview).

---

## 2. Arquitectura propuesta

Mantendremos el **90% del código en un workspace propio** y un parche mínimo sobre `openwave-studio/opendj`:

```text
dj-copilot/ (workspace Rust independiente)
├── crates/
│   ├── copilot-core/      # Tipos de dominio, Camelot, scoring y generador de recetas (sin I/O)
│   ├── copilot-store/     # SQLite (WAL), migraciones, repositorio y caché en memoria
│   ├── copilot-indexer/   # Scanner de archivos + análisis batch con stratum-dsp (feature decode)
│   ├── copilot-cli/       # CLI para indexar, inspeccionar scores y probar recetas sin UI
│   └── copilot-bridge/    # Servidor local / adaptador de estado (JSON/IPC) para desacoplar UI
└── opendj-overlay/        # Parche fino sobre openwave-studio/opendj (panel lateral Slint)
```

### Flujo de datos

1. **Offline (importación / background worker):**
   - `copilot-indexer` detecta archivos nuevos o modificados (hash rápido por tamaño + mtime o SHA-256 parcial).
   - Llama a `stratum_dsp::analyze_file` y `stratum_dsp::waveform_overview` (con la feature `decode` de Symphonia).
   - Si `AnalysisResult::confidence` marca `MultimodalBpm`, `WeakTonality` o `TempoVariation`, guarda las flags para penalizar o advertir en el ranking.
   - Calcula un vector compacto de *features* acústicos ("vibra v1": energía RMS, balance low/mid/high, densidad de transientes/beats, rango dinámico) y segmenta energía por bloques de 8/16 compases.
   - Persiste todo en SQLite (`docs/DATA_SCHEMA.sql`).

2. **En vivo (estado de decks -> recomendaciones):**
   - `openDJ` (o un mock del CLI en desarrollo) envía un snapshot del deck maestro:
     ```json
     {
       "deck_id": 1,
       "track_id": 42,
       "position_sec": 148.2,
       "bpm_current": 126.0,
       "key_camelot": "8A",
       "next_downbeat_sec": 148.68,
       "bars_remaining_to_outro": 16,
       "is_playing": true
     }
     ```
   - `copilot-core` consulta candidatos precargados/indexados, excluye tracks ya reproducidos en la sesión y calcula el **score compuesto** en `< 5 ms`.
   - Devuelve el **Top 3**, cada uno con su `transition_recipe` y el conteo al próximo *downbeat*.

3. **UI (panel lateral Slint en `openDJ`):**
   - Muestra únicamente información accionable para no saturar al DJ:
     - **Cabecera:** clave actual, BPM actual, barra de cuenta regresiva (`Next Downbeat` / `Mix In`).
     - **Tarjetas Top 3:** Título/Artista, badge Camelot (`8A -> 9A`), ΔBPM (`+1.6%`), badge de energía (`↑` / `=` / `↓`), botón `Load`.
     - **Receta expandida del track seleccionado/cargado:** Cue de entrada, duración (`16 bars`), swap de EQ y nota de filtro.

---

## 3. Modelo de Scoring y Micro-Recetas (Determinista)

### 3.1 Fórmula de compatibilidad (`score ∈ [0, 100]`)

```text
score = 0.35 * harmonic_score
      + 0.30 * bpm_score
      + 0.20 * energy_vibe_score
      + 0.15 * context_bonus
```

- **`harmonic_score` (0..100):** basado en distancia en la rueda de Camelot:
  - Misma clave (`8A -> 8A`): `100`
  - Adyacente ±1 (`8A -> 7A / 9A`): `90`
  - Relativa mayor/menor (`8A -> 8B`): `85`
  - Modulación de energía (+2 semitonos / ±2 en rueda): `65`
  - Cambio de energía fuerte (+7): `55`
  - Resto: `10`–`35` (penalizado si hay `WeakTonality`).
- **`bpm_score` (0..100):** evalúa `abs(bpm_b - bpm_a) / bpm_a` y también múltiplos `0.5x` / `2x`:
  - `<= 2%`: `100`
  - `<= 4%`: `85`
  - `<= 6%`: `65`
  - `<= 8%`: `40`
  - `> 8%`: `0` (filtrado por defecto salvo modo "open format").
- **`energy_vibe_score` (0..100):** similitud coseno entre los vectores acústicos normalizados (`vibe_vec`) + ajuste según el objetivo actual de sesión (`build`, `hold`, `cooldown`).
- **`context_bonus` (0..100):** historial positivo en `transition_history`, penalización si se ignoró recientemente (`user_feedback`) y penalización fuerte si ya sonó en la sesión activa.

### 3.2 Reglas para Micro-Recetas

| Caso detectado | Duración | Cue sugerido | EQ Swap | Filtro / FX |
|---|---|---|---|---|
| BPM cercano (`<= 3%`) + outro largo | `16 bars` | Inicio de intro percusiva | Low B al 0%, subir a 100% en bar 9 (bajar Low A) | HPF suave en A desde bar 13 |
| BPM cercano + cambio de energía alto (`ΔE > 0.2`) | `8 bars` | 4 compases antes del drop/vocal | Cut rápido de Low A en downbeat de drop | Reverb/Echo tail en A en bar 8 |
| Diferencia de BPM media (`3–6%`) | `8 bars` | Break o intro sin vocal | Mantener mids limpios; swap en bar 5 | Sync + HPF progresivo en A |
| Half-time / Double-time (`0.5x` / `2x`) | `4 bars` | Phrase downbeat limpio | Kill lows de A antes de soltar B | Loop corto de 4 beats + echo out |
| Track con `TempoVariation` o baja confianza | `4 bars` | Primer downbeat manual | Fade rápido sin encimar bombos | Echo out + corte limpio |

---

## 4. Plan de Ejecución por Fases (6–8 semanas a ritmo indie)

### Fase 0 — Bootstrap del workspace y contratos (Días 1–3)
- **Tareas:**
  - Crear Cargo workspace (`copilot-core`, `copilot-store`, `copilot-indexer`, `copilot-cli`).
  - Integrar `rusqlite` (bundled o system) y cargar `docs/DATA_SCHEMA.sql` como migración `001_init.sql`.
  - Definir structs compartidos en `copilot-core` (`TrackMeta`, `AnalysisSnapshot`, `DeckState`, `Recommendation`, `TransitionRecipe`).
  - Preparar un directorio de prueba con ~20–30 tracks libres de derechos / propios para benchmarking.
- **DoD (Criterio de éxito):** `cargo test` pasa en verde y la DB SQLite se crea idempotentemente.

### Fase 1 — Indexador DSP con `stratum-dsp` (Semana 1–2)
- **Tareas:**
  - Scanner recursivo (`walkdir`) con detección incremental por ruta, tamaño y `mtime`.
  - Integración de `stratum-dsp` (v2.2.x, feature `decode`) en un pool controlado (`rayon` limitado a `N-1` cores o prioridad baja) para no saturar la máquina.
  - Mapeo de `stratum_dsp::Key` a notación estándar + **rueda de Camelot** (`1A`..`12B`).
  - Extracción de `waveform_overview` (p. ej. 256 o 512 puntos) y cálculo de `vibe_vec` ligero (energía por bandas, crest factor, RMS por segmentos).
  - Detección simple de `intro_end`, `outro_start` y `peak_energy` usando ventanas de 8/16 compases sobre `BeatGrid.bars`.
- **DoD:** CLI `copilot-cli index <dir>` procesa 100 tracks sin crashear, guarda flags de confianza y permite consultar BPM/Key/Camelot desde SQLite.

### Fase 2 — Motor de recomendación y micro-recetas (Semana 3)
- **Tareas:**
  - Implementar `camelot_score`, `bpm_score`, `vibe_similarity` y `context_bonus` con tests unitarios exhaustivos.
  - Implementar el motor de reglas de `TransitionRecipe` con explicación corta en 1 línea (`reason`).
  - Agregar soporte de **modo de energía** (`build` / `hold` / `cooldown`) y exclusión de tracks ya tocados en la sesión.
  - Agregar comando `copilot-cli recommend --track <id> --mode build`.
- **DoD:** Latencia P95 de recomendación `< 5 ms` sobre una librería simulada de 10,000 tracks en SQLite.

### Fase 3 — Bridge local y sincronización de downbeat (Semana 4)
- **Tareas:**
  - Crear `copilot-bridge` (JSON sobre socket local / HTTP localhost / channel directo para embed en Rust).
  - Implementar el calculador de cuenta regresiva a partir de `BeatGrid.downbeats` + `position_sec` + `bpm_current`.
  - Registrar eventos de sesión: `track_loaded`, `recommendation_shown`, `recommendation_accepted`, `recommendation_dismissed`, `transition_completed`.
  - Simulador en CLI (`copilot-cli simulate`) que reproduce un avance de reloj para probar la UI antes de tocar `openDJ`.
- **DoD:** El bridge responde a cambios de `DeckState` en `< 5 ms` y actualiza con precisión el conteo al próximo downbeat.

### Fase 4 — Integración del panel lateral en `openwave-studio/opendj` (Semanas 5–6)
- **Tareas:**
  - Clonar y compilar `openwave-studio/opendj` con `cargo run --profile fast --bin opendj`.
  - Crear un adaptador fino que lea el estado de los decks en memoria y exponga una acción `load_track(deck_id, path)`.
  - Construir un componente Slint minimalista (`CopilotPanel.slint`) acoplable/colapsable como panel lateral:
    - Top 3 con badges (`Camelot`, `ΔBPM`, `Energía`) y acción rápida de carga.
    - Tarjeta de micro-receta (`Cue`, `Bars`, `EQ Swap`, `FX`).
    - Barra de cuenta regresiva sincronizada al *downbeat*.
  - Conectar el indexador en segundo plano para que **jamás** bloquee el hilo de audio ni los FPS de las waveforms.
- **DoD:** Mezcla real de 30 minutos con 2 decks usando el panel lateral sin *xruns* de audio ni caídas visibles de frame rate.

### Fase 5 — Vibra v2 (embeddings offline) y pulido v1 (Semanas 7–8)
- **Tareas:**
  - Evaluar mejora opcional de `vibe_vec` usando un modelo de audio ligero cuantizado en ONNX (`ort`) en batch *offline* (solo si el `vibe_vec` DSP de la Fase 1 se queda corto).
  - Ajustar pesos del scoring usando los datos reales acumulados en `user_feedback` y `transition_history`.
  - Pruebas en Linux (PipeWire/ALSA) y macOS; documentar estado en Windows (preview).
  - Empaquetar release v1.0, README con GIF demo y guía de instalación.
- **DoD:** Build release reproducible, tests en CI, métricas de CPU/RAM documentadas y demo en vivo grabada.

---

## 5. Presupuesto de Rendimiento (Objetivos v1)

| Métrica | Objetivo |
|---|---|
| Latencia de recomendación (P95, 10k tracks) | `< 5 ms` |
| Uso de RAM adicional del copiloto (sin modelo ONNX) | `< 50 MB` |
| Impacto en el hilo de audio | `0 ms` (cero bloqueos, cero locks compartidos) |
| Tiempo de arranque del panel/bridge | `< 200 ms` |
| Dependencia de red | `0` (100% local / offline) |

---

## 6. Riesgos clave y mitigación

| Riesgo | Impacto | Mitigación |
|---|---|---|
| Cambios rápidos en `openwave-studio/opendj` (`v0.9.x` beta) | Alto | Mantener todo el core en nuestro workspace; limitar el diff en `openDJ` a un adaptador y un archivo Slint. |
| Detección errónea de BPM/Key (mitad/doble o tonos débiles) | Medio | Leer `AnalysisFlag` de `stratum-dsp`, permitir override manual en UI y contemplar ratios `0.5x`/`2x`. |
| Bugs de controladoras en `openDJ` | Medio | Validar primero en Linux/macOS con teclado + controladora de prueba (ej. DDJ-FLX4); no tocar mapeos MIDI. |
| Degradación por embeddings pesados | Medio | Calcular siempre *offline* en batch; empezar v1 con features DSP baratas antes de añadir ONNX. |
| Conflictos de licencia GPL | Bajo (OSS) / Alto (cerrado) | Mantener el código abierto bajo licencia compatible si se distribuye junto con `openDJ`. |

---

## 7. Checklist de seguimiento

- [x] Inicializar el workspace Cargo y aplicar `docs/DATA_SCHEMA.sql`.
- [x] Completar **Fase 1** (`copilot-cli index`) con `stratum-dsp`.
- [x] Completar **Fase 2** y **Fase 3** (`copilot-core`, `copilot-bridge`, UI web y benchmark `< 5 ms` en 10k tracks).
- [x] Integrar el overlay Slint + parche sobre `openwave-studio/opendj` y validar build en CI (`build-opendj.yml`).
- [ ] Definir el nombre definitivo de la suite / plugin.
- [ ] Probar el binario `openDJ + Copilot` en una sesión real de 30 min con 2 decks (0 *xruns*, FPS estables).
- [ ] Calibrar pesos de scoring con feedback real y evaluar *vibra v2* (ONNX *offline*) para v1.0.
