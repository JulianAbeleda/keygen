#!/usr/bin/env python3
"""Regenerate attributed calibration data from pinned upstream source files.

Usage: python scripts/generate-humanoid-tables.py human_trait.gd skeleton_profile.cpp OUT
No network or executable evaluation. See crates/humanoid/NOTICE.md for provenance.
"""
import ast
import json
import hashlib
import re
import sys
from pathlib import Path


def array(text, name):
    tail = text.split('const ' + name, 1)[1].split('=', 1)[1]
    block = tail[:tail.index('\n]') + 2]
    block = re.sub(r'#[^\n]*', '', block)
    block = re.sub(r'(?:Quaternion|Vector3)\(([^)]*)\)', r'[\1]', block)
    return ast.literal_eval(block.strip())


def generate(trait_path, profile_path, output):
    for path, expected in [(trait_path, '015b93b3c139806e529f4e1083f3021e0df76a86'), (profile_path, 'f08b53c5f52237cda84cc85d7efa712ec687c588')]:
        raw = Path(path).read_bytes()
        actual = hashlib.sha1(b'blob ' + str(len(raw)).encode() + b'\0' + raw).hexdigest()
        if actual != expected:
            raise ValueError(f'Unpinned source: {path}: {actual} != {expected}')
    trait, profile = Path(trait_path).read_text(), Path(profile_path).read_text()
    names = array(trait, 'GodotHumanNames')
    records = {}
    for index, name in re.findall(r'bones.write\[(\d+)\].bone_name = "([^"]+)"', profile):
        prefix = r'bones.write\[' + index + r'\]'
        parent = re.search(prefix + r'.bone_parent = "([^"]+)"', profile)
        pose = re.search(prefix + r'.reference_pose = Transform3D\(([^)]+)\)', profile)
        values = [float(x) for x in pose[1].split(',')]
        records[name] = {'name': name, 'parent': names.index(parent[1]) if parent and parent[1] in names else None,
                         'rest_basis_rows': [values[i:i+3] for i in [0,3,6]], 'rest_position': values[9:12]}
    data = {'bones': [records[n] for n in names]}
    for key, source in [('muscle_names','MuscleName'),('axes','MuscleFromBone'),('maximum','MuscleDefaultMax'),
                        ('minimum','MuscleDefaultMin'),('pre','preQ_exported'),('post_inverse','postQ_inverse_exported'),('signs','Signs')]:
        data[key] = array(trait, source)
    Path(output).write_text(json.dumps(data, indent=2) + '\n')


if __name__ == '__main__':
    generate(*sys.argv[1:])
