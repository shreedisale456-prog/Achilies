# Workspace Rule: Free & Local Models Only

- **Strict Zero-Paid-Models Policy:** Never select, invoke, or recommend any paid cloud model across any modality (text, image, video, speech/TTS, decision/classification, embeddings, rerank, or STT).
- **Approved OpenRouter `:free` & Local Models Only:** See [FREE_MODELS_POLICY.md](file:///G:/hermes-desktop/docs/FREE_MODELS_POLICY.md).
  - Primary Default Text Model: `nvidia/nemotron-3.5-super-vl:free`
  - Approved Text Fallbacks: `~z-ai/glm-latest:free`, `z-ai/glm-5.3:free`, `nvidia/nemotron-3.5-lightning:free`, `nvidia/nemotron-3-ultra-550b-a55b:free`, `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free`
  - TTS: `fish-audio/s3-pro:free`
  - Decisions API (`/api/alpha/decisions`, NOT chat completions): `perplexity/pplx-decider-v1.3:free`
  - Embeddings (`/api/v1/embeddings`): `nvidia/nemotron-3.5-embed-1b:free`, `nvidia/nemotron-3.5-embed-8b:free`
  - Rerank (`/api/v1/rerank`): `nvidia/nemotron-3.5-rerank-8b:free`
  - STT / Transcription: Local Whisper only.
- **Rust Guardrail:** `free_models_only` defaults to `true` inside Hermes Desktop; paid models are rejected with `403 Forbidden`.
