//! Pure, bounded Unity text-clip importer. No editor, files, display or account.
//! Output is reference-skeleton FK, not Mecanim root-motion/IK equivalence.
mod curves;
mod rotation;
pub use curves::{parse_clip, Clip};
use glam::{DMat3, DQuat, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "keygen.humanoid-motion.v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tables {
    bones: Vec<ReferenceBone>,
    muscle_names: Vec<String>,
    axes: Vec<[i32; 3]>,
    maximum: Vec<f64>,
    minimum: Vec<f64>,
    pre: Vec<[f64; 4]>,
    post_inverse: Vec<[f64; 4]>,
    signs: Vec<[f64; 3]>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReferenceBone {
    name: String,
    parent: Option<usize>,
    rest_basis_rows: [[f64; 3]; 3],
    rest_position: [f64; 3],
}
fn tables() -> Tables {
    serde_json::from_str(include_str!("../data/reference.json")).expect("embedded reference tables")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub rest_position: [f64; 3],
    /// Parent-local xyzw quaternion. This is T-pose, NOT zero muscles.
    pub rest_rotation: [f64; 4],
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub time: f64,
    pub local_rotations: Vec<[f64; 4]>,
    /// Original Unity channels, without a handedness change or IK evaluation.
    pub source_body_and_goals: BTreeMap<String, f64>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub schema: String,
    pub profile: String,
    pub coordinates: String,
    pub name: String,
    pub fps: u32,
    pub duration: f64,
    pub source_start: f64,
    pub source_loop: bool,
    pub bones: Vec<Bone>,
    pub missing_muscles: Vec<String>,
    pub limitations: Vec<String>,
    pub frames: Vec<Frame>,
}

/// Evaluate scalar curves and convert muscles to parent-local rotations.
/// The caller must explicitly choose how to handle the retained body/IK goals.
pub fn convert(clip: &Clip, fps: u32) -> Result<Motion, String> {
    if !(1..=120).contains(&fps) {
        return Err("fps must be in 1..=120".into());
    }
    let t = tables();
    let duration = clip.stop - clip.start;
    if !duration.is_finite()
        || !clip.start.is_finite()
        || clip.start < 0.0
        || !(0.0..=300.0).contains(&duration)
    {
        return Err("invalid clip range".into());
    }
    if duration * fps as f64 > 10_000.0 {
        return Err("output exceeds 10000 samples".into());
    }
    let bones: Vec<Bone> = t
        .bones
        .iter()
        .map(|b| {
            let rows = b.rest_basis_rows;
            let m = DMat3::from_cols_array_2d(&rows).transpose();
            // Upstream thumb basis is rounded; orthonormalize before quaternion conversion.
            let y = m.y_axis.normalize();
            let x = (m.x_axis - y * m.x_axis.dot(y)).normalize();
            let q = DQuat::from_mat3(&DMat3::from_cols(x, y, x.cross(y))).normalize();
            Bone {
                name: b.name.clone(),
                parent: b.parent,
                rest_position: b.rest_position,
                rest_rotation: q.to_array(),
            }
        })
        .collect();
    let mut frames: Vec<Frame> = Vec::new();
    let steps = (duration * fps as f64 - 1e-4).ceil().max(0.0) as usize;
    for step in 0..=steps {
        let time = if step == steps {
            duration
        } else {
            (step as f64 / fps as f64).min(duration)
        };
        let values: Vec<f64> = t
            .muscle_names
            .iter()
            .map(|n| clip.sample(n, clip.start + time).unwrap_or(0.0))
            .collect();
        let triplets: Vec<[f64; 3]> = t
            .axes
            .iter()
            .map(|axes| axes.map(|i| if i < 0 { 0.0 } else { values[i as usize] }))
            .collect();
        let mut rotations = Vec::new();
        for (i, triplet) in triplets.iter().enumerate() {
            let mut own = *triplet;
            // Match the attributed Unidot reference profile's limb correction.
            let donor = match i {
                3 => Some(1),
                4 => Some(2),
                5 => Some(3),
                6 => Some(4),
                15 => Some(13),
                16 => Some(14),
                17 => Some(15),
                18 => Some(16),
                _ => None,
            };
            let correction = if let Some(d) = donor {
                own[0] *= 0.5;
                rotation::evaluate(&t, d, [triplets[d][0] * 0.5, 0.0, 0.0], true)
            } else {
                DQuat::IDENTITY
            };
            let mut q = (correction * rotation::evaluate(&t, i, own, false)).normalize();
            if !q.is_finite() {
                return Err(format!("non-finite rotation at {time}, bone {i}"));
            }
            if let Some(previous) = frames.last() {
                if q.dot(DQuat::from_array(previous.local_rotations[i])) < 0.0 {
                    q = -q;
                }
            }
            rotations.push(q.to_array());
        }
        let goals: BTreeMap<String, f64> = clip
            .curves
            .iter()
            .filter(|(n, _)| !t.muscle_names.contains(n))
            .map(|(n, c)| (n.clone(), c.sample(clip.start + time)))
            .collect();
        if !goals.values().all(|v: &f64| v.is_finite()) {
            return Err("non-finite sampled body/goal curve".into());
        }
        frames.push(Frame {
            time,
            local_rotations: rotations,
            source_body_and_goals: goals,
        });
    }
    Ok(Motion {schema:SCHEMA.into(),profile:"unidot-default-fk-v1".into(),coordinates:"right-handed-y-up-godot; local-quaternion-xyzw".into(),name:clip.name.clone(),fps,duration,source_start:clip.start,source_loop:clip.loop_time,bones,
        missing_muscles:t.muscle_names.iter().filter(|n| !clip.curves.contains_key(*n)).cloned().collect(),
        limitations:vec!["Reference-avatar default muscle limits; custom Avatar calibration is not supported.".into(),"Root/body and hand/foot IK curves are retained as source data, not applied. Hips stay at reference pose.".into(),"No Animator controllers, additive layers, loop blending, events, constraints or facial expressions.".into(),"Not verified for numerical equivalence with Unity; validate the target rig visually.".into()],frames})
}

/// Reference world pose, useful for adapters and calibration tests.
pub fn rest_world(bones: &[Bone]) -> Result<Vec<(DVec3, DQuat)>, String> {
    fn resolve(
        i: usize,
        b: &[Bone],
        out: &mut [Option<(DVec3, DQuat)>],
        visiting: &mut [bool],
    ) -> Result<(DVec3, DQuat), String> {
        if i >= b.len() {
            return Err("invalid parent index".into());
        }
        if let Some(v) = out[i] {
            return Ok(v);
        }
        if visiting[i] {
            return Err("cyclic skeleton".into());
        }
        visiting[i] = true;
        let p = DVec3::from_array(b[i].rest_position);
        let q = DQuat::from_array(b[i].rest_rotation);
        let v = if let Some(parent) = b[i].parent {
            let (pp, pq) = resolve(parent, b, out, visiting)?;
            (pp + pq * p, pq * q)
        } else {
            (p, q)
        };
        out[i] = Some(v);
        visiting[i] = false;
        Ok(v)
    }
    let mut out = vec![None; bones.len()];
    let mut visiting = vec![false; bones.len()];
    for i in 0..bones.len() {
        resolve(i, bones, &mut out, &mut visiting)?;
    }
    Ok(out.into_iter().map(Option::unwrap).collect())
}

#[cfg(test)]
mod tests;
