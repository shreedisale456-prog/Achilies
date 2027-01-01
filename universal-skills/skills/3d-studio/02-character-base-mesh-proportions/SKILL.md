---
name: character-base-mesh-proportions
description: Generate metric-scaled human or stylized cartoon base meshes with named anatomical vertex groups and adjust proportions non-destructively.
---

# Character Base Mesh & Proportions

Use this skill as the foundation before clothing, rigging, or posing a character.

## Constraints
- Keep `subsurf_level <= 2` during creation (`0–1` when draping garments).
- Maintain real-world metric heights (`height_m` ~ `1.50–1.90` for realistic/tailoring, `1.10–1.60` for `cartoon_hero`/`chibi`).

## Step Sequence
1. Call `character_create_mannequin(style, height_m, subsurf_level=1)` choosing `"tailoring_mannequin"`, `"realistic_male"`, `"realistic_female"`, `"cartoon_hero"`, or `"chibi"`.
2. Tune silhouette with `character_sculpt_proportions` (`shoulder_width`, `waist_ratio`, `hip_ratio`, `head_scale`, `limb_length`).
3. Verify proportions and bounding box with `mesh_inspect_topology` and `render_qa_sheet(target_object=..., engine="WORKBENCH")`.
4. Add facial/cartoon expressions cleanly via `character_add_shape_key` (`blink`, `smile`, `brow_raise`, `squash`, `stretch`).
