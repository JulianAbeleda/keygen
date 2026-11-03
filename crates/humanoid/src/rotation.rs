// Adapted from Unidot humanoid/transform_util.gd, Apache-2.0.
// Copyright 2023-present Lyuma and contributors; Copyright 2022-2023 lox9973.
// Changes: Rust port; explicit missing-axis handling; normalize rounded calibration.
use super::Tables;
use glam::DQuat;

pub(crate) fn swing_twist(x: f64, y: f64, z: f64) -> DQuat {
    let yz = y.hypot(z);
    let sinc = if yz.abs() < 1e-8 {
        0.5
    } else {
        (yz / 2.0).sin() / yz
    };
    let (tx, tw) = (x / 2.0).sin_cos();
    let sw = (yz / 2.0).cos();
    DQuat::from_xyzw(
        sw * tx,
        (z * tx + y * tw) * sinc,
        (z * tw - y * tx) * sinc,
        sw * tw,
    )
}
pub(crate) fn evaluate(t: &Tables, i: usize, v: [f64; 3], from_post: bool) -> DQuat {
    let mut a = [0.0; 3];
    for axis in 0..3 {
        let m = t.axes[i][axis];
        if m >= 0 {
            let limit = if v[axis] >= 0.0 {
                t.maximum[m as usize]
            } else {
                -t.minimum[m as usize]
            };
            a[axis] = v[axis] * limit.to_radians() * t.signs[i][axis];
        }
    }
    let post = DQuat::from_array(t.post_inverse[i]).normalize();
    let pre = if from_post {
        post.inverse()
    } else {
        DQuat::from_array(t.pre[i]).normalize()
    };
    (pre * swing_twist(a[0], -a[1], -a[2]) * post).normalize()
}
