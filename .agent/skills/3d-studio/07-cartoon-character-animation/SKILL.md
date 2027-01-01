---
name: cartoon-character-animation
description: Animate stylized 3D cartoon characters with bounce cycles, volume-preserving squash-and-stretch, stepped CONSTANT interpolation, and auto-cleaned EEVEE/Workbench MP4 renders.
---

# Cartoon Character Animation

Use this skill for expressive cartoon character motion on Intel HD 530 / 8 GB RAM.

## Constraints
- Cap animation ranges strictly at `<= 120` frames (`cycle_frames=16`, `cycles=1..4`).
- Keep `keep_frames=false` in `render_animation_mp4` so temporary PNG sequences are auto-deleted.

## Step Sequence
1. Configure timeline via `anim_set_timeline(frame_start=1, frame_end=16, fps=12)`.
2. Keyframe lively stride motion with `anim_generate_walk_cycle(armature_name, style="cartoon_bounce", cycle_frames=16, cycles=1)`.
3. Add volume-preserving squash-and-stretch (`anim_cartoon_squash_stretch(..., stepped_on_2s=true)`) or facial expression keys (`anim_set_keyframe(target_type="SHAPE_KEY", ...)`).
4. Optional snappy timing: `anim_set_interpolation(target_name, interpolation="CONSTANT")` for stepped-on-2s cartoon motion.
5. Add subtle camera motion (`anim_camera_move("orbit", angle_deg=35)`) and render `render_animation_mp4(engine="WORKBENCH"|"EEVEE", width=512, height=512)`.
