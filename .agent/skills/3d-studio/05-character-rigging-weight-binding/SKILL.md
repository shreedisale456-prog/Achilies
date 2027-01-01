---
name: character-rigging-weight-binding
description: Build fitted humanoid armatures with optional IK, bind meshes via Automatic Weights, inspect joints, pose characters, and attach bone-parented props.
---

# Character Rigging & Weight Binding

Use this skill to rig any `character_create_mannequin` character for studio posing or animation.

## Step Sequence
1. Call `rig_create_humanoid(target_object, add_ik=True, bind_weights=True)` (uses vertex groups and Automatic Weights cleanly).
2. Inspect generated bones, hierarchy, and constraints via `rig_inspect(armature_name)`.
3. Test deformation using `rig_set_pose(armature_name, pose_name="CONTRAPPOSTO")` or custom `bone_rotations_deg`.
4. Attach accessories/props with `character_attach_accessory(armature_name, bone_name="head"|"hand.R", preset="hat"|"glasses"|"hair_blockout"|"cape"|"prop_baton")`.
5. Render `render_qa_sheet(engine="WORKBENCH")` to check silhouettes and joint weights; call `rig_reset_pose` before starting fresh animations.
