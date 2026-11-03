# Headless humanoid clip conversion

KeyGen can sample supported Unity text `.anim` muscle clips without Unity,
an account, an editor, or a display. The `keygen-motion` CLI produces versioned
JSON with 55 reference bones and sampled parent-local rotations. Blender can
use the accompanying reader to retarget those rotations to a character.

This is a bounded reference-FK converter, not general Unity compatibility.
Body/root and hand/foot IK channels are retained in their original Unity
coordinates but **not applied**. The first character test uses upper-body
gestures with planted feet; it does not establish full-body motion fidelity.

```sh
cargo run -p keygen-humanoid --bin keygen-motion -- convert gesture.anim \
  --output gesture.json --mode fk-reference --fps 30
```

The output must not already exist. Explicit `fk-reference` mode acknowledges
that body and IK goals are not evaluated. Conversion validates the complete
input before creating output. The library accepts text in memory and performs
no I/O; the CLI owns filesystem access. A failed write may leave a partial file.

## Supported subset

| Input | Behavior |
| --- | --- |
| One text AnimationClip, serialized version 6 or 7 | Supported |
| Animator class95 float curves, empty/null path, no script | Supported |
| 95 canonical muscle names | Default limits, signed swing/twist conversion |
| Missing muscle curves | Neutral value zero; names reported in output |
| Unweighted version3 keys, stored slopes | Cubic Hermite interpolation |
| Infinite step slopes; constant extrapolation | Supported |
| RootT/RootQ and left/right hand/foot T/Q | Sampled and retained, not solved |
| Clip start/stop range and loop-time flag | Range sampled; loop flag retained |
| T-pose calibration and limb twist distribution | Pinned Unidot/Godot profile |
| Compressed, generic transform, object-reference, event curves | Rejected |
| Weighted keys, duplicate/non-increasing times, unknown bindings | Rejected |
| Additive reference pose, mirror, cycle offset, loop blending | Rejected |
| Custom Avatar muscle limits, controllers, layers, facial expressions | Not implemented |

Unity metadata such as bounds and redundant editor curves is not evaluated.
Root bake flags do not change the exported raw source goals. No implicit root
reconstruction, contact solving, loop smoothing, cloth or hair simulation occurs.
Up to 64 MiB of input, 300 seconds, 120 fps and 10,000 output intervals are allowed.

## Output and Blender integration

`keygen.humanoid-motion.v1` uses the `unidot-default-fk-v1` profile. Reference
bones have names, parent indices, parent-local positions and xyzw T-pose
quaternions. Frame rotations are absolute **parent-local** rotations on that
reference skeleton, not deltas, not world rotations. Zero muscle values are
not the T-pose. Source body/goals stay in Unity coordinates, separate from the
right-handed Y-up reference skeleton. Consumers must not treat RootT as a
pelvis translation.

Inside Blender, put `adapters/blender` on `sys.path` and use:

```python
from keygen_motion import KeygenMotion
motion = KeygenMotion("gesture.json")
t_pose = motion.rest
pose = motion.world(1.0)
```

The reader returns Blender Z-up world matrices keyed by lower-camel-case
humanoid names. It interpolates adjacent quaternion samples, accumulates the
parent hierarchy and converts coordinates. To retarget, calibrate the target
rest pose first, then apply source world rotation deltas to that calibrated
pose. Do not directly copy local quaternions onto a differently oriented rig.
The reader deliberately does not apply the preserved root/IK channels.

## Validation and remaining work

Synthetic Rust tests cover Hermite timing, step boundaries, invalid/unsupported
input, reference index/name mapping, signed limits, non-Euler swing/twist,
zero-muscle versus T-pose, reference twist donation, FK hierarchy, endpoint
roundoff and output serialization. Private downloaded fixtures are kept outside
Git. No claim of numerical parity with Unity is made.

A local test converted five user-supplied clips (four EmoteBox gestures and one
Moiland cheer) with all 95 muscle channels present. Outputs have 181, 286, 271,
251 and 307 samples at 30 fps. A six-second wave was retargeted to an existing
character in Blender 5.2.3 and rendered as 180 frames; H.264 full decoding passed.
The character and third-party assets are not part of KeyGen. The independent
review rated the bounded converter 8/10, while the provisional wave visuals
rated approximately 6.5/10 (spread fingers, abrupt opening, static expression).
That engineering score is not a polished-animation acceptance score. The
Blender adapter's synthetic tests also verify Y-up to Z-up conversion, parent
hierarchy, midpoint quaternion interpolation and malformed-input rejection.

Before enabling full-body use, implement and independently validate body
orientation/center-of-mass reconstruction, target-avatar calibration and IK
goals. Before production use on any character, inspect hand silhouettes,
transitions and contacts in a rendered sequence. See
[source attribution](../crates/humanoid/NOTICE.md).
