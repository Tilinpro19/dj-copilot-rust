# Decisiones de Arquitectura (ADRs)

## ADR-001: Base en `openwave-studio/opendj` en vez de fork de Mixxx
- **Contexto:** Mixxx tiene la mayor madurez y compatibilidad de controladoras, pero arrastra C++/Qt/QML legacy. `openwave-studio/opendj` es Rust nativo con UI Slint y ya hereda más de 200 mapeos de controladoras.
- **Decisión:** Usar `openwave-studio/opendj` como host de la v1, manteniendo el motor del copiloto desacoplado.
- **Consecuencia:** Iteración mucho más rápida para un MVP ligero; se asume que `openDJ` sigue en beta (riesgo bajo para portafolio/práctica, a revisar si se busca uso en cabinas críticas).

## ADR-002: Motor determinista en vivo (sin LLM en el camino crítico)
- **Contexto:** Una app de DJ necesita respuestas instantáneas y predecibles; un LLM añade latencia, consumo de RAM y riesgo en vivo.
- **Decisión:** El Top 3, las micro-recetas y la cuenta regresiva al *downbeat* usan reglas heurísticas + scoring numérico en Rust (`< 5 ms`, offline). Un LLM queda relegado (en v2+) a preparación previa de sets o búsqueda en lenguaje natural.

## ADR-003: Análisis DSP y embeddings estrictamente *offline*
- **Contexto:** Analizar audio en caliente compite con el hilo de audio y arruina la fluidez de las waveforms.
- **Decisión:** Usar `stratum-dsp` (Rust puro, feature opcional `decode` con Symphonia) en batch en segundo plano y persistir todo en SQLite (WAL). Los embeddings neuronales (ONNX) se postergan hasta validar si las *features* DSP ligeras de v1 bastan.

## ADR-004: Fork mínimo y workspace propio
- **Contexto:** `openwave-studio/opendj` avanza muy rápido (`v0.9.x`, nightly builds). Un fork profundo genera conflictos constantes.
- **Decisión:** Desarrollar `copilot-core`, `copilot-store`, `copilot-indexer`, `copilot-cli` y `copilot-bridge` en un repositorio independiente y mantener en `openDJ` solo un adaptador de estado y un panel lateral en Slint.

## ADR-005: Consideración de licencia GPL
- **Contexto:** Tanto Mixxx como `openwave-studio/opendj` usan licencias GPL (`openDJ`: código GPL-2.0-or-later, binarios GPL-3.0 por Slint).
- **Decisión:** Asumir modelo open source para la v1. Si en el futuro se quisiera un producto comercial cerrado, el diseño desacoplado permite reutilizar el motor propio sobre otro host con licencia permisiva.
