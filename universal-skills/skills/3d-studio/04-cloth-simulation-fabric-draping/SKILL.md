---
name: cloth-simulation-fabric-draping
description: Configure Blender cloth collision, calibrated fabric presets, RAM-safe cloth bakes (<=120 frames, quality<=10), and static mesh freezing with tailoring details.
---

# Cloth Simulation & Fabric Draping

Use this skill after drafting garment panels around a mannequin.

## 8 GB RAM Guardrails
- Never pass `quality > 10`, `collision_quality > 4`, or `frame_end - frame_start + 1 > 120`.
- Always freeze finished drapes via `cloth_freeze_to_mesh` to free point-cache RAM.

## Step Sequence
1. Enable collision on the mannequin (and floor if skirt/coat) via `cloth_setup_collision(object_name, thickness_outer=0.008, cloth_friction=8.0)`.
2. Configure the garment via `cloth_configure_fabric(object_name, fabric_preset="heavy_wool", quality=5, collision_quality=2, use_sewing_springs=True, pin_vertex_group="pin")`.
3. Bake frames `1..28` via `cloth_simulate_bake(object_name, frame_start=1, frame_end=28)`.
4. Inspect drape in `render_qa_sheet(engine="WORKBENCH")`. If no exploding/clipping occurs, call `cloth_freeze_to_mesh(object_name, solidify_thickness=0.008, subsurf_level=1)` then add finish via `garment_add_details` (`collar_band`, `button_placket`, `seam_piping`).
