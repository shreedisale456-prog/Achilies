---
name: hard-surface-asset-modeling
description: Model clean, quad-friendly hard-surface 3D assets via hermes-3d-studio MCP with beveled edges, watertight topology verification, and fast Workbench 4-angle QA.
---

# Hard-Surface Asset Modeling

Use this skill for props, furniture, devices, architectural pieces, and accessories in `G:\hermes-3d-studio`.

## Constraints
- Never exceed `SUBSURF` `levels <= 4` (prefer `1` or `2`).
- Never pass `C:` or `G:\Blender` paths. Save `.blend` files in `G:\hermes-3d-studio\projects\` and exports in `exports\`.

## Step Sequence
1. Call `scene_new(preset="studio_cyclorama")`.
2. Build primary volumes via `mesh_create_primitive` and align via `object_transform`.
3. Refine silhouettes using `mesh_edit_ops` (`inset_faces`, `extrude_faces`, `bevel_edges`, `loop_cut`) and `modifier_add` (`BEVEL`, `SOLIDIFY`, `MIRROR`, `ARRAY`, `WEIGHTED_NORMAL`).
4. Run `mesh_inspect_topology` on every hero mesh: confirm `non_manifold_edges == 0`, `potential_inward_faces == 0`, and non-zero `dimensions`.
5. Run `render_qa_sheet(engine="WORKBENCH")` (`~3.5s`) and inspect FRONT, BACK, 3/4 RIGHT, and TOP before final `CYCLES` render or `asset_export`.
