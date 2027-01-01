---
name: pbr-materials-fabrics-uvs
description: Unwrap UVs cleanly and build physically plausible PBR materials (wool weave, skin subsurface, brushed metal, ceramic) with procedural or image texture maps.
---

# PBR Materials, Fabrics & UVs

Use this skill for realistic garments, skin, props, and textured hero assets.

## Step Sequence
1. Unwrap meshes cleanly via `mesh_uv_unwrap(object_name, method="smart_project", margin=0.02)` before applying image maps or UV weaves.
2. For procedural apparel/props, use `material_create_pbr` with calibrated inputs:
   - **Heavy Wool / Knit:** `sheen_weight=0.65`, `roughness=0.82`, `procedural_pattern="fabric_weave"`, `pattern_scale=45.0`, `bump_strength=0.18`.
   - **Silk / Satin:** `roughness=0.26`, `sheen_weight=0.45`, `coat_weight=0.15`.
   - **Skin / Mannequin Clay:** `subsurface_weight=0.18`, `roughness=0.48`.
3. For local PBR map textures, load paths inside `G:\hermes-3d-studio\` via `material_apply_image_texture(albedo_path, roughness_path, normal_path, bump_path)`.
4. Assign via `material_assign` and verify surface response in `render_frame(engine="CYCLES", samples=16)`.
