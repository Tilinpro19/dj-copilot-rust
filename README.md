# DJ Copilot Rust (v1 Plan)

Plan técnico y arquitectura para construir un **copiloto IA ligero, local y familiar** para DJs sobre el ecosistema Rust ([`openwave-studio/opendj`](https://github.com/openwave-studio/opendj) + [`stratum-dsp`](https://github.com/HLLMR/stratum-dsp) + SQLite).

> **Estado:** Fase de planificación (v1 Blueprint). Sin código de producción todavía.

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

## Estructura del repositorio

```text
.
├── README.md                        # Resumen del proyecto y principios
├── docs/
│   ├── IMPLEMENTATION_PLAN.md       # Plan completo v1 (fases, APIs, KPIs, DoD)
│   ├── ARCHITECTURE_DECISIONS.md    # ADRs (base, IA offline, fork mínimo, GPL)
│   └── DATA_SCHEMA.sql              # Esquema SQLite listo para migración inicial
└── .gitignore
```

## Hoja de ruta resumida (v1)

| Fase | Entregable | Enfoque |
|---|---|---|
| **Fase 0** | Setup y contrato de datos | Workspace Rust, SQLite + migraciones, fixture de tracks |
| **Fase 1** | Indexador DSP (`stratum-dsp`) | Escaneo de carpetas, BPM/Key/BeatGrid/Waveform en batch |
| **Fase 2** | Motor de recomendación y recetas | Scoring Camelot + BPM + energía, micro-recetas por reglas |
| **Fase 3** | Bridge / Estado en vivo | Adaptador CLI/IPC y contrato JSON para decks en tiempo real |
| **Fase 4** | Panel lateral en `openDJ` (Slint) | Top 3, micro-receta, cuenta regresiva sincronizada al downbeat |
| **Fase 5** | Vibra offline y pulido v1 | Features/embeddings ligeros, historial de transiciones y QA |

Lee el detalle completo en [`docs/IMPLEMENTATION_PLAN.md`](docs/IMPLEMENTATION_PLAN.md).

## Licencia y compatibilidad

Este repositorio de planificación no incluye código de terceros todavía. Para la fase de integración, ten en cuenta que [`openwave-studio/opendj`](https://github.com/openwave-studio/opendj) se distribuye bajo **GPL-2.0-or-later** (binarios bajo **GPL-3.0** por Slint), por lo que cualquier distribución binaria combinada debe respetar esos términos.
