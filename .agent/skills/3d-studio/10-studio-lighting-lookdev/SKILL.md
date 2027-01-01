---
name: studio-lighting-lookdev
description: Set up calibrated three-point, editorial dramatic, softbox, cartoon sun, or procedural HDRI lighting presets and auto-framed cameras.
---

# Studio Lighting & Look-Dev

Use this skill to illuminate garments, characters, and products cleanly on Cycles CPU+OIDN or EEVEE Next.

## Step Sequence
1. Apply a base rig with `light_setup_preset(preset="three_point_studio"|"editorial_dramatic"|"soft_product_box"|"cartoon_flat_sun"|"hdri_world")`.
2. Fine-tune key/rim accent lights using `light_add_or_edit` with Kelvin color temperatures (`color_temp_k=3200` warm key, `color_temp_k=6500` cool rim).
3. Auto-frame the subject via `camera_create_or_aim(target_object=..., auto_frame=True, azimuth_deg=32, elevation_deg=18, focal_length_mm=55)`.
4. Verify contrast ratios with `render_frame(engine="CYCLES", width=512, height=512, samples=16)`.
