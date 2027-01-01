---
name: multi-angle-visual-qa-repair
description: Run mandatory multi-angle 1024x1024 QA contact sheets, detect floating geometry, cloth clipping, or inverted normals, save checkpoints, and repair systematically.
---

# Multi-Angle Visual QA & Repair

Never declare a 3D asset, character, or garment complete after a single camera angle. Always run this QA loop.

## Step Sequence
1. Run `mesh_inspect_topology` to detect `non_manifold_edges > 0`, `ngons`, or `potential_inward_faces > 0`.
2. If normals or open holes exist, call `checkpoint_save("before_qa_repair")` then `mesh_edit_ops(operation="recalc_normals"|"fill_holes"|"merge_by_distance")`.
3. Render `render_qa_sheet(target_object=..., engine="WORKBENCH")` (`~3.5s`) — inspect **FRONT**, **BACK**, **3/4 RIGHT**, and **TOP**.
4. Verify:
   - Feet / base rest on `z = 0` (`bbox_world.min[2] ~ 0`).
   - Cloth covers body smoothly without tearing or severe clipping.
   - Accessories align onto their parent bone without floating gaps.
5. Re-render QA sheet after any fix until all 4 quadrants pass cleanly.
