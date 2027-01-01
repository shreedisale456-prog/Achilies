---
name: garment-pattern-drafting-sewing
description: Draft sewing-ready multi-panel 3D apparel patterns or custom 2D polygon panels with zero-face sewing springs aligned to a mannequin.
---

# Garment Pattern Drafting & Sewing

Use this skill to create realistic 3D garments prepared for Blender's sewing-spring cloth solver.

## Constraints
- Confirm vertex count remains `<= 45,000` (`resolution="draft"` or `"studio"`).
- Always draft garments around an existing mannequin whose feet sit at `z = 0`.

## Step Sequence
1. Ensure the target mannequin exists (`character_create_mannequin`).
2. Either generate a tailored block via `garment_create_preset(target_character, garment_type, fit="regular", resolution="studio")`, OR draft custom panels with `garment_draft_panel(points_2d, mirror_x=True)` and stitch edges with `garment_add_seams`.
3. Inspect panel spacing via `render_qa_sheet(engine="WORKBENCH")` to verify panels sit cleanly outside the mannequin mesh with zero initial intersection before cloth simulation.
