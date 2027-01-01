---
name: low-ram-render-video-pipeline
description: Enforce 8 GB RAM / 2C4T discipline across rendering, cloth baking, orphan datablock purging, MP4 encoding, and clean daemon teardown.
---

# Low-RAM Render & Video Pipeline

Keep `blender.exe` safely inside this Windows 10 x64 8 GB RAM / i3-6100 (3 Cycles threads) budget.

## Hard Rules
- Use `WORKBENCH` (`~3.5s`) for fast pose/geometry/garment-drape drafts.
- Use `CYCLES` CPU + `OPENIMAGEDENOISE` (`samples=12..16`, `512x512` draft / `1024x1024` final) for realistic stills.
- Use `BLENDER_EEVEE_NEXT` specifically for stylized toon cel-shading.
- Keep `frame_count <= 120`, `quality <= 10`, `cloth verts <= 45,000`, and `keep_frames=false`.

## Cleanup Checklist
1. Freeze heavy cloth caches as soon as bake finishes via `cloth_freeze_to_mesh`.
2. Call `kernel_memory_purge` after animation renders or heavy scene swaps to purge orphan meshes/materials/actions and print settled Working Set MB.
3. Monitor `kernel_health` (`working_set_mb`, `peak_working_set_mb`, `checkpoint_count`).
4. When a studio session finishes, call `kernel_shutdown` to exit `blender.exe` cleanly (`0` stray PIDs).
