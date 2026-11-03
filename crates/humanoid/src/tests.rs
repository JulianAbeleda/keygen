use super::*;
use glam::{DQuat, DVec3};

fn fixture(attribute: &str) -> String {
    // Original synthetic curve: two seconds, zero at both ends, tangent +2 then0.
    format!(
        r#"%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!74 &7400000
AnimationClip:
  serializedVersion: 6
  m_Name: synthetic
  m_Legacy: 0
  m_Compressed: 0
  m_HasGenericRootTransform: 0
  m_HasMotionFloatCurves: 0
  m_RotationCurves: []
  m_CompressedRotationCurves: []
  m_EulerCurves: []
  m_PositionCurves: []
  m_ScaleCurves: []
  m_PPtrCurves: []
  m_Events: []
  m_AnimationClipSettings:
    m_StartTime: 0
    m_StopTime: 2
    m_LoopTime: 0
    m_HasAdditiveReferencePose: 0
    m_Mirror: 0
    m_CycleOffset: 0
    m_LoopBlend: 0
    m_OrientationOffsetY: 0
    m_Level: 0
  m_FloatCurves:
  - attribute: {attribute}
    path:
    classID: 95
    script: {{fileID: 0}}
    curve:
      serializedVersion: 2
      m_PreInfinity: 2
      m_PostInfinity: 2
      m_RotationOrder: 4
      m_Curve:
      - {{serializedVersion: 3, time: 0, value: 0, inSlope: 0, outSlope: 2, tangentMode: 0, weightedMode: 0}}
      - {{serializedVersion: 3, time: 2, value: 0, inSlope: 0, outSlope: 0, tangentMode: 0, weightedMode: 0}}
"#
    )
}
fn close(a: DQuat, b: DQuat) {
    assert!(a.dot(b).abs() > 1.0 - 1e-10, "{a:?} != {b:?}");
}

#[test]
fn utf8_bom_before_yaml_directive_is_supported() {
    let plain = fixture("Spine Front-Back");
    let with_bom = format!("\u{feff}{plain}");
    let a = parse_clip(&plain).unwrap();
    let b = parse_clip(&with_bom).unwrap();
    assert_eq!(a.name, b.name);
    assert_eq!(
        a.sample("Spine Front-Back", 1.0),
        b.sample("Spine Front-Back", 1.0)
    );
}

#[test]
fn hermite_duration_step_and_endpoints() {
    let c = parse_clip(&fixture("Spine Front-Back")).unwrap();
    assert_eq!(c.sample("Spine Front-Back", 1.0), Some(0.5));
    assert_eq!(c.sample("Spine Front-Back", f64::NAN), None);
    assert_eq!(c.sample("Spine Front-Back", -1.0), Some(0.0));
    assert_eq!(c.sample("Spine Front-Back", 3.0), Some(0.0));
    let step = fixture("Spine Front-Back")
        .replace("outSlope: 2", "outSlope: .inf")
        .replace("time: 2, value: 0", "time: 2, value: 1");
    let c = parse_clip(&step).unwrap();
    assert_eq!(c.sample("Spine Front-Back", 1.99), Some(0.0));
    assert_eq!(c.sample("Spine Front-Back", 2.0), Some(1.0));
}
#[test]
fn malformed_and_unsupported_inputs_fail_closed() {
    for source in [
        fixture("Invented Muscle"),
        fixture("Spine Front-Back").replace("weightedMode: 0", "weightedMode: 1"),
        fixture("Spine Front-Back").replace("time: 2", "time: 0"),
        fixture("Spine Front-Back").replace("m_Mirror: 0", "m_Mirror: 1"),
        fixture("Spine Front-Back").replace("value: 0", "value: .nan"),
        fixture("Spine Front-Back").replace("m_Legacy: 0", "m_Legacy: 1"),
        fixture("Spine Front-Back")
            .replace("m_Name: synthetic", "m_Name: synthetic\n  newBehavior: 1"),
        format!("{}\n---\nother: value", fixture("Spine Front-Back")),
    ] {
        assert!(parse_clip(&source).is_err());
    }
}
#[test]
fn swing_twist_is_not_euler_and_zero_is_not_t_pose() {
    let q = rotation::swing_twist(0.4, 0.6, -0.2);
    // Independently decomposed swing about normalizedYZ, then twist aboutX.
    let swing = DQuat::from_axis_angle(DVec3::new(0.0, 0.6, -0.2).normalize(), 0.6_f64.hypot(-0.2));
    close(q, swing * DQuat::from_rotation_x(0.4));
    assert!(
        q.dot(DQuat::from_euler(glam::EulerRot::XYZ, 0.4, 0.6, -0.2))
            .abs()
            < 0.999
    );
    let t = tables();
    let neutral = rotation::evaluate(&t, 13, [0.0; 3], false);
    close(
        neutral,
        (DQuat::from_array(t.pre[13]).normalize()
            * DQuat::from_array(t.post_inverse[13]).normalize())
        .normalize(),
    );
    assert!(neutral.dot(DQuat::IDENTITY).abs() < 0.99);
    // Missingaxes must not accidentally use muscle94, even for nonzero input.
    close(rotation::evaluate(&t, 0, [1.0; 3], false), DQuat::IDENTITY);
}
#[test]
fn asymmetric_limits_and_reference_indices() {
    let t = tables();
    assert_eq!(t.bones[54].name, "UpperChest");
    assert_eq!(t.axes[54], [8, 7, 6]);
    assert_eq!(t.bones[24].name, "LeftThumbMetacarpal");
    assert_eq!(t.bones[25].name, "LeftThumbProximal");
    let base = rotation::evaluate(&t, 11, [0.0; 3], false);
    let pos = rotation::evaluate(&t, 11, [0.0, 0.0, 1.0], false);
    let neg = rotation::evaluate(&t, 11, [0.0, 0.0, -1.0], false);
    assert!((base.angle_between(pos).to_degrees() - 30.0).abs() < 1e-8);
    assert!((base.angle_between(neg).to_degrees() - 15.0).abs() < 1e-8);
}
#[test]
fn conversion_preserves_goals_and_parent_local_t_pose() {
    let c = parse_clip(&fixture("RootT.y")).unwrap();
    let m = convert(&c, 30).unwrap();
    assert_eq!(m.frames.len(), 61);
    assert_eq!(m.frames[30].source_body_and_goals["RootT.y"], 0.5);
    assert_eq!(m.missing_muscles.len(), 95);
    assert_eq!(m.frames[0].local_rotations, m.frames[30].local_rotations);
    let w = rest_world(&m.bones).unwrap();
    let p = |name: &str| w[m.bones.iter().position(|b| b.name == name).unwrap()].0;
    assert!((p("LeftHand").y - p("LeftUpperArm").y).abs() < 1e-10);
    assert!(p("LeftHand").x > p("LeftUpperArm").x);
    assert!(p("RightHand").x < p("RightUpperArm").x);
    let encoded = serde_json::to_string(&m).unwrap();
    let _: Motion = serde_json::from_str(&encoded).unwrap();
    assert!(serde_json::from_str::<Motion>(&encoded.replacen(
        "\"schema\":",
        "\"unknown\":1,\"schema\":",
        1
    ))
    .is_err());
}
#[test]
fn twist_donation_matches_declared_unidot_profile() {
    let c = parse_clip(&fixture("Left Arm Twist In-Out")).unwrap();
    let m = convert(&c, 1).unwrap();
    let t = tables();
    close(
        DQuat::from_array(m.frames[1].local_rotations[13]),
        rotation::evaluate(&t, 13, [0.5, 0.0, 0.0], false),
    );
    close(
        DQuat::from_array(m.frames[1].local_rotations[15]),
        rotation::evaluate(&t, 13, [0.25, 0.0, 0.0], true)
            * rotation::evaluate(&t, 15, [0.0; 3], false),
    );
    let c = parse_clip(&fixture("Left Forearm Twist In-Out")).unwrap();
    let m = convert(&c, 1).unwrap();
    close(
        DQuat::from_array(m.frames[1].local_rotations[15]),
        rotation::evaluate(&t, 15, [0.25, 0.0, 0.0], false),
    );
    close(
        DQuat::from_array(m.frames[1].local_rotations[17]),
        rotation::evaluate(&t, 15, [0.25, 0.0, 0.0], true)
            * rotation::evaluate(&t, 17, [0.0; 3], false),
    );
}
#[test]
fn fk_parent_rotates_child_position_not_own_head() {
    let b = vec![
        Bone {
            name: "a".into(),
            parent: None,
            rest_position: [1.0, 0.0, 0.0],
            rest_rotation: DQuat::from_rotation_z(std::f64::consts::FRAC_PI_2).to_array(),
        },
        Bone {
            name: "b".into(),
            parent: Some(0),
            rest_position: [1.0, 0.0, 0.0],
            rest_rotation: DQuat::from_rotation_x(1.0).to_array(),
        },
    ];
    let w = rest_world(&b).unwrap();
    assert!((w[0].0 - DVec3::X).length() < 1e-10);
    assert!((w[1].0 - DVec3::new(1.0, 1.0, 0.0)).length() < 1e-10);
}

#[test]
fn version7_binding_and_float_duration_roundoff() {
    let v7 = fixture("Spine Front-Back")
        .replace("serializedVersion: 6", "serializedVersion: 7")
        .replace(
            "  - attribute:",
            "  - serializedVersion: 2\n    flags: 0\n    attribute:",
        )
        .replace("m_StopTime: 2", "m_StopTime: 2.0000005");
    let c = parse_clip(&v7).unwrap();
    let m = convert(&c, 30).unwrap();
    assert_eq!(m.frames.len(), 61);
    assert_eq!(m.frames.last().unwrap().time, c.stop);
    assert!(parse_clip(&v7.replace("flags: 0", "flags: 1")).is_err());
}

#[test]
fn finite_keys_cannot_overflow_sampled_goals_silently() {
    let source = fixture("RootT.y")
        .replace("outSlope: 2", "outSlope: 1e308")
        .replace("m_StopTime: 2", "m_StopTime: 16")
        .replace("time: 2", "time: 16");
    let c = parse_clip(&source).unwrap();
    assert!(convert(&c, 30).is_err());
}
