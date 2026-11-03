"""Run with Blender --background --factory-startup --python-exit-code 1 --python FILE."""
import copy
import json
import math
from pathlib import Path
import sys
import tempfile
sys.path.insert(0, str(Path(__file__).parent))
from keygen_motion import KeygenMotion
from mathutils import Vector


def main():
    data = {'schema': 'keygen.humanoid-motion.v1', 'profile': 'unidot-default-fk-v1',
            'coordinates': 'right-handed-y-up-godot; local-quaternion-xyzw',
            'name': 'synthetic', 'fps': 1, 'duration': 1, 'source_start': 0,
            'source_loop': False, 'missing_muscles': [], 'limitations': [],
            'bones': [dict(name='Hips', parent=None, rest_position=[0, 1, 0], rest_rotation=[0, 0, 0, 1]),
                      dict(name='Head', parent=0, rest_position=[1, 0, 0], rest_rotation=[0, 0, 0, 1])],
            'frames': [dict(time=0, local_rotations=[[0, 0, 0, 1]]*2, source_body_and_goals={}),
                       dict(time=1, local_rotations=[[0, 0, 2**-.5, 2**-.5], [0, 0, 0, 1]], source_body_and_goals={})]}
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory)/'motion.json'
        path.write_text(json.dumps(data))
        motion = KeygenMotion(path)
        def close(a, b):
            assert (a-Vector(b)).length < 1e-5, (list(a), b)
        close(motion.rest['hips'].translation, (0, 0, 1))
        close(motion.world(0)['head'].translation, (1, 0, 1))
        close(motion.world(.5)['head'].translation, (2**-.5, 0, 1+2**-.5))
        close(motion.world(1)['head'].translation, (0, 0, 2))
        close(motion.world(5)['head'].translation, (0, 0, 2))
        for kind in ['schema', 'unknown', 'cycle', 'time', 'quaternion']:
            bad = copy.deepcopy(data)
            if kind == 'schema': bad['schema'] = 'unknown'
            if kind == 'unknown': bad['extra'] = True
            if kind == 'cycle': bad['bones'][0]['parent'] = 1
            if kind == 'time': bad['frames'][1]['time'] = 0
            if kind == 'quaternion': bad['bones'][0]['rest_rotation'] = [0, 0, 0, 0]
            path.write_text(json.dumps(bad))
            try:
                KeygenMotion(path)
            except ValueError:
                continue
            raise AssertionError('accepted '+kind)
    print('KEYGEN BLENDER ADAPTER TESTS PASSED')


if __name__ == '__main__':
    main()
