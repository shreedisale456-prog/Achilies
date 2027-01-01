---
name: realistic-animation-camera-direction
description: Direct realistic walk or runway cycles, smooth Bezier easing, depth-of-field camera moves, and Cycles CPU+OIDN video output.
---

# Realistic Animation & Camera Direction

Use this skill for photorealistic runway walks, product reveals, and editorial look-dev motion.

## Step Sequence
1. Set cinematic frame rate (`anim_set_timeline(frame_start=1, frame_end=24, fps=24)`).
2. Generate grounded body mechanics with `anim_generate_walk_cycle(armature_name, style="realistic_walk"|"runway_stride", cycle_frames=24, cycles=1)`.
3. Configure smooth `EASE_IN_OUT` Bezier F-Curves via `anim_set_interpolation(..., interpolation="BEZIER", easing="EASE_IN_OUT")`.
4. Set focal length / shallow DoF (`camera_create_or_aim(focal_length_mm=65, dof_fstop=2.8)`) and add `anim_camera_move("dolly_in"|"orbit"|"pan_reveal")`.
5. Preview fast with `render_animation_mp4(engine="WORKBENCH")` first, then render final look with `engine="CYCLES"` (`samples=12..16`, `threads=3` enforced).
