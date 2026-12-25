# DJ Copilot Rust (v1)

[![CI](https://github.com/Tilinpro19/dj-copilot-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/Tilinpro19/dj-copilot-rust/actions/workflows/ci.yml)

Plan técnico y motor funcional de un **copiloto IA ligero, local y familiar** para DJs sobre el ecosistema Rust ([`openwave-studio/opendj`](https://github.com/openwave-studio/opendj) + [`stratum-dsp`](https://github.com/HLLMR/stratum-dsp) + SQLite).

> **Estado:** Fases 0–3 + QA/CI/Benchmark 10k tracks completados (`0.606 ms` P95 en 10,000 tracks, objetivo `< 5 ms`), UI web standalone en `copilot-bridge` lista y *overlay* Slint de Fase 4 compilado en GitHub Actions (`Build openDJ + Copilot`). Siguiente: validar el binario `openDJ + Copilot` en una mezcla real de 30 min.

## Visión de la v1

Una suite de DJ rápida y familiar con un **panel lateral nativo de copiloto** que lee el estado de los decks en memoria y ofrece, **100% offline y en < 5 ms**:

1. **Top 3 de tracks compatibles** (BPM, rueda de Camelot, energía y similitud acústica/vibra).
2. **Micro-receta de transición determinista** (cue sugerido, duración en compases, swap de EQ y filtro/efecto).
3. **Barra visual de cuenta regresiva sincronizada al downbeat** para clavar la entrada.

## Principios de ingeniería

- **Cero LLM en el camino crítico:** el ranking y las recetas en vivo son deterministas y locales.
- **Audio thread intocable:** el análisis DSP y el cálculo de embeddings corren *offline* o en un worker de baja prioridad.
- **Fork mínimo:** la lógica del copiloto vive en un crate/módulo independiente; la integración en `openwave-studio/opendj` se limita al adaptador de estado y el panel lateral en Slint.
- **Latencia y huella bajas:** SQLite embebido (WAL mode), sin daemons pesados ni dependencias C innecesarias en el analizador (`stratum-dsp`).

## Inicio rápido (CLI)

```bash
# Ejecutar toda la suite de tests
cargo test --workspace

# Indexar una carpeta de música en SQLite
cargo run -p copilot-cli -- index /ruta/a/tu/musica

# Ver tracks analizados (BPM, Camelot, energía)
cargo run -p copilot-cli -- list

# Obtener Top 3 + micro-receta para el track ID 1 en modo build
cargo run -p copilot-cli -- recommend --track 1 --mode build

# Simular avance en vivo con cuenta regresiva al downbeat en terminal
cargo run -p copilot-cli -- simulate --track 1 --mode build

# Levantar el bridge HTTP/JSON local + UI web standalone (http://127.0.0.1:7878)
cargo run -p copilot-cli -- serve --bind 127.0.0.1:7878
```

## Estructura del repositorio

```text
.
├── Cargo.toml                            # Workspace Rust (edition 2024)
├── crates/
│   ├── copilot-core/                     # Camelot, scoring determinista, micro-recetas y countdown
│   ├── copilot-store/                    # SQLite (WAL), migraciones, historial y feedback
│   ├── copilot-indexer/                  # Escaneo incremental + análisis batch con stratum-dsp
│   ├── copilot-bridge/                   # Motor en memoria (CopilotEngine), bridge HTTP/JSON y UI web
│   └── copilot-cli/                      # CLI (index, list, recommend, simulate, serve, feedback, stats)
├── opendj-overlay/
│   ├── src/copilot.rs                    # Adaptador de estado y controlador de UI para openDJ
│   ├── ui/copilot_panel.slint            # Panel lateral Slint listo para incrustar en openDJ
│   ├── opendj-integration.patch          # Parche mínimo sobre openwave-studio/opendj
│   └── INTEGRATION.md                    # Guía de integración mínima sobre openwave-studio/opendj
├── .github/workflows/
│   ├── ci.yml                            # Formato, clippy, tests y benchmark 10k tracks
│   └── build-opendj.yml                  # Build manual de openDJ + Copilot (Linux x86_64)
├── docs/
│   ├── IMPLEMENTATION_PLAN.md            # Plan completo v1 (fases, APIs, KPIs, DoD)
│   ├── ARCHITECTURE_DECISIONS.md         # ADRs (base, IA offline, fork mínimo, GPL)
│   └── DATA_SCHEMA.sql                   # Esquema SQLite
└── .gitignore
```

## Hoja de ruta resumida (v1)

| Fase | Entregable | Estado |
|---|---|---|
| **Fase 0** | Setup y contrato de datos (`copilot-core`, `copilot-store`) | ✅ Hecho |
| **Fase 1** | Indexador DSP (`copilot-indexer` con `stratum-dsp`) | ✅ Hecho |
| **Fase 2** | Motor de recomendación, micro-recetas y `copilot-cli` | ✅ Hecho |
| **Fase 3** | Bridge local / Estado en vivo (`copilot-bridge`, UI web, `serve`, `simulate`) | ✅ Hecho |
| **Fase 4** | Panel lateral Slint + parche + build CI en `openDJ` (`opendj-overlay`) | 🟡 Compila; falta prueba real 30 min |
| **Fase 5** | Vibra v2 (embeddings offline) y pulido v1 | ⏳ Pendiente |

Lee el detalle completo en [`docs/IMPLEMENTATION_PLAN.md`](docs/IMPLEMENTATION_PLAN.md).

## Licencia y compatibilidad

Este repositorio de planificación no incluye código de terceros todavía. Para la fase de integración, ten en cuenta que [`openwave-studio/opendj`](https://github.com/openwave-studio/opendj) se distribuye bajo **GPL-2.0-or-later** (binarios bajo **GPL-3.0** por Slint), por lo que cualquier distribución binaria combinada debe respetar esos términos.
