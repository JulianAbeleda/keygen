"""Read KeyGen reference-FK motion inside Blender; no target-specific names.

Sample world matrices in Blender Z-up. The frame's hips remain at reference
pose; raw source body/IK goals are intentionally not applied by this adapter.
"""
import bisect
import json
import math
from pathlib import Path
from mathutils import Matrix, Quaternion, Vector


class KeygenMotion:
    def __init__(self, path):
        self.data = json.loads(Path(path).read_text())
        expected = {'schema', 'profile', 'coordinates', 'name', 'fps', 'duration',
                    'source_start', 'source_loop', 'bones', 'missing_muscles', 'limitations', 'frames'}
        if set(self.data) != expected:
            raise ValueError('Unknown or missing motion fields')
        if self.data['schema'] != 'keygen.humanoid-motion.v1':
            raise ValueError('Unsupported KeyGen motion schema')
        if self.data['profile'] != 'unidot-default-fk-v1':
            raise ValueError('Unsupported reference profile')
        if self.data['coordinates'] != 'right-handed-y-up-godot; local-quaternion-xyzw':
            raise ValueError('Unsupported coordinate convention')
        self.nodes = self.data['bones']
        if not self.nodes or any(set(b) != {'name', 'parent', 'rest_position', 'rest_rotation'} for b in self.nodes):
            raise ValueError('Invalid bone fields')
        self.bones = {b['name'][0].lower() + b['name'][1:]: i for i, b in enumerate(self.nodes)}
        if len(self.bones) != len(self.nodes):
            raise ValueError('Duplicate bone names')
        for b in self.nodes:
            if len(b['rest_position']) != 3 or any(not math.isfinite(v) for v in b['rest_position']):
                raise ValueError('Invalid rest position')
            if b['parent'] is not None and type(b['parent']) is not int:
                raise ValueError('Invalid parent type')
        self.duration = self.data['duration']
        if not math.isfinite(self.duration) or self.duration < 0:
            raise ValueError('Invalid duration')
        if any(set(f) != {'time', 'local_rotations', 'source_body_and_goals'} for f in self.data['frames']):
            raise ValueError('Invalid frame fields')
        self.times = [f['time'] for f in self.data['frames']]
        if not self.times or any(not math.isfinite(t) for t in self.times) or any(b <= a for a, b in zip(self.times, self.times[1:])):
            raise ValueError('Frame times must strictly increase')
        if self.times[0] != 0 or abs(self.times[-1] - self.duration) > 1e-5:
            raise ValueError('Frame range does not match duration')
        if any(len(f['local_rotations']) != len(self.nodes) for f in self.data['frames']):
            raise ValueError('Wrong rotation count')
        self.rest = self.world(None)

    @staticmethod
    def quaternion(q):
        if len(q) != 4 or any(not math.isfinite(v) for v in q):
            raise ValueError('Invalid quaternion')
        out = Quaternion((q[3], *q[:3]))
        if abs(out.magnitude - 1) > 1e-4:
            raise ValueError('Non-unit quaternion')
        return out.normalized()

    def world(self, time):
        rotations = None
        if time is not None:
            if not math.isfinite(time):
                raise ValueError('Invalid sample time')
            t = max(self.times[0], min(time, self.times[-1]))
            hi = min(len(self.times)-1, bisect.bisect_right(self.times, t))
            lo = max(0, hi-1)
            w = (t-self.times[lo]) / (self.times[hi]-self.times[lo]) if hi != lo else 0
            a, b = [self.data['frames'][i]['local_rotations'] for i in (lo, hi)]
            rotations = [self.quaternion(x).slerp(self.quaternion(y), w) for x, y in zip(a, b)]
        # Left multiplication converts source world transforms into Blender world.
        # Relative delta Rpose*Rrest^-1 then conjugates the basis change naturally.
        basis = Matrix.Rotation(math.pi/2, 4, 'X')
        out, visiting = {}, set()

        def get(i):
            if i in out:
                return out[i]
            if i in visiting or not 0 <= i < len(self.nodes):
                raise ValueError('Invalid skeleton hierarchy')
            visiting.add(i)
            b = self.nodes[i]
            q = rotations[i] if rotations is not None else self.quaternion(b['rest_rotation'])
            local = Matrix.LocRotScale(Vector(b['rest_position']), q, Vector((1, 1, 1)))
            parent = basis if b['parent'] is None else get(b['parent'])
            out[i] = parent @ local
            visiting.remove(i)
            return out[i]

        return {name: get(i) for name, i in self.bones.items()}
