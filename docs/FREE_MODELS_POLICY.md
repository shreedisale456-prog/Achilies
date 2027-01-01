# Hermes Desktop & Antigravity — Strict Free-Only Model Policy

## Mandatory Rule
Zero paid models may ever be invoked across **any** modality (text, image, video, speech, decision/classification, embeddings, rerank, or speech-to-text transcription). Only OpenRouter `:free` endpoints and verified local runtimes (e.g., local Whisper, local Ollama/vLLM/LM Studio on `127.0.0.1` / `localhost`) are permitted.

## Approved Free & Local Model Roster

| Modality | Endpoint / Provider | Exact Model Slug | Human Label | Role |
|---|---|---|---|---|
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `nvidia/nemotron-3.5-super-vl:free` | NVIDIA: Nemotron 3.5 Super VL (free) | **Primary Default** |
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `~z-ai/glm-latest:free` | Z.ai: GLM Latest (free) | Approved Fallback |
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `z-ai/glm-5.3:free` | Z.ai: GLM 5.3 (free) | Approved Fallback |
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `nvidia/nemotron-3.5-lightning:free` | NVIDIA: Nemotron 3.5 Lightning (free) | Approved Fallback |
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `nvidia/nemotron-3-ultra-550b-a55b:free` | NVIDIA: Nemotron 3 Ultra (free) | Approved Fallback |
| **Text / Chat / Agent** | OpenRouter `/api/v1/chat/completions` | `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free` | NVIDIA: Nemotron 3 Nano Omni (free) | Approved Fallback |
| **Speech / TTS** | OpenRouter Audio / Speech `:free` | `fish-audio/s3-pro:free` | Fish Audio: S3 Pro (free) | Approved Free TTS |
| **Decision / Classification / Routing** | OpenRouter Decisions API (`/api/alpha/decisions`, NOT chat completions) | `perplexity/pplx-decider-v1.3:free` | Perplexity: Decider V1.3 (free) | Approved Free Decider |
| **Embeddings** | OpenRouter Embeddings API (`/api/v1/embeddings`) | `nvidia/nemotron-3.5-embed-1b:free` | NVIDIA: Nemotron 3.5 Embed 1B (free) | Approved Free Embeddings |
| **Embeddings** | OpenRouter Embeddings API (`/api/v1/embeddings`) | `nvidia/nemotron-3.5-embed-8b:free` | NVIDIA: Nemotron 3.5 Embed 8B (free) | Approved Free Embeddings |
| **Rerank** | OpenRouter Rerank API (`/api/v1/rerank`) | `nvidia/nemotron-3.5-rerank-8b:free` | NVIDIA: Nemotron 3.5 Rerank 8B (free) | Approved Free Reranker |
| **Transcription / STT** | Local Whisper (`stt.provider: "local"`) | `base` (local) | Local Whisper | Zero-cost Local STT |

## Enforcement Layers
1. **Antigravity Rules & SOP:** Never call `hermes_set_model` or configure paid cloud models.
2. **Hermes Persistent Memory & Config:** `MEMORY.md`, `USER.md`, and `config.yaml` default to `nvidia/nemotron-3.5-super-vl:free` and `stt.provider: "local"`.
3. **Rust Backend Guard (`free_models_only = true`):** `set_active_model` and `POST /v1/models/select` enforce HTTP `403 Forbidden` / IPC error on any non-local model whose slug does not end in `:free`.
