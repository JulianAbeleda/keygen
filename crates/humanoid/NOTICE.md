# Humanoid conversion provenance

The Rust parser, CLI, output schema, tests, and Blender adapter are KeyGen code.
The following open-source references supply the calibration and conversion math.
No Unity executable, runtime library, C# assembly, or decompiled engine source is
included or invoked. Downloaded animation assets are private test inputs and are
not included in this repository.

## Unidot reference profile (Apache-2.0)

Copyright 2023-present Lyuma and contributors.
Copyright 2022-2023 lox9973.

- [human_trait.gd](https://github.com/V-Sekai/unidot_importer/blob/main/humanoid/human_trait.gd), Git blob `015b93b3c139806e529f4e1083f3021e0df76a86`.
- [transform_util.gd](https://github.com/V-Sekai/unidot_importer/blob/main/humanoid/transform_util.gd), Git blob `7d3a733b5c0d5df5bc96143f9496cca5280d584b`.

`data/reference.json` contains the adapted muscle names, axis indices, signs,
default limits and pre/post quaternions. `src/rotation.rs` ports the swing/twist
math into Rust, explicitly skips absent axes, and normalizes rounded calibration
quaternions. These adaptations retain the Apache-2.0 license in
`licenses/Apache-2.0.txt`.

## Unidot clip conversion (MIT)

Copyright (c) 2021-present Lyuma and contributors; 2022-2023 lox9973;
2016 Hector Martin; 2014-present Godot Engine contributors.

The limb-twist distribution in `src/lib.rs` follows
[object_adapter.gd](https://github.com/V-Sekai/unidot_importer/blob/main/object_adapter.gd),
Git blob `6e0f93ccdb618c90a0d3f6447fb36917be95edbd`, lines 2781–2802.
This intentionally reproduces the reference's asymmetric donation: recipient
twist is halved and half the raw donor twist is premultiplied in its post frame.
It is not presented as a verified reconstruction of Unity's internal algorithm.
See `licenses/Unidot-MIT.txt`.

## Godot reference skeleton (MIT)

Copyright (c) 2014-present Godot Engine contributors.
Copyright (c) 2007-2014 Juan Linietsky, Ariel Manzur.

Bone hierarchy, positions and parent-local T-pose bases come from
[skeleton_profile.cpp](https://github.com/godotengine/godot/blob/master/scene/resources/skeleton_profile.cpp),
Git blob `f08b53c5f52237cda84cc85d7efa712ec687c588`.
`scripts/generate-humanoid-tables.py` maps records by bone name into Unidot's
Mono-index order. At runtime, rounded thumb bases are orthonormalized before
conversion to quaternions. See `licenses/Godot-MIT.txt`.

Regenerate the data with the pinned upstream files:

```sh
python scripts/generate-humanoid-tables.py human_trait.gd skeleton_profile.cpp \
  crates/humanoid/data/reference.json
```
