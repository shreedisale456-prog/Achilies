---
name: cartoon-stylized-cel-shading
description: Configure vibrant 3D cartoon cel-shading using BLENDER_EEVEE_NEXT, Standard color management, stepped ShaderToRGB ColorRamps, and inverted-hull outlines.
---

# Cartoon Stylized Cel-Shading

Use this skill for 3D cartoon look-dev. Remember: **Cycles cannot evaluate `ShaderToRGB`**, so cartoon shaders MUST render with `BLENDER_EEVEE_NEXT`.

## Step Sequence
1. Call `anim_create_toon_scene_preset(samples=8)` to switch to `BLENDER_EEVEE_NEXT`, set vibrant `Standard` color management, and configure directional sun + sky fill lighting.
2. Build stylized materials with `material_create_toon(name, base_color, shadow_color, highlight_color, rim_light=True, outline_object=..., outline_thickness=0.010)` so crisp ink outlines wrap the target mesh.
3. Assign materials via `material_assign`.
4. Verify cel bands and outline weight with `render_qa_sheet(engine="EEVEE")` or `render_frame(engine="EEVEE")`.
