use serde::Deserialize;
use serde_yaml_ng::Value;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Clip {
    pub name: String,
    pub start: f64,
    pub stop: f64,
    pub loop_time: bool,
    pub(crate) curves: BTreeMap<String, Curve>,
}
impl Clip {
    pub fn sample(&self, name: &str, time: f64) -> Option<f64> {
        if !time.is_finite() {
            return None;
        }
        self.curves.get(name).map(|c| c.sample(time))
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Key {
    #[serde(rename = "serializedVersion")]
    version: u32,
    time: f64,
    value: f64,
    #[serde(rename = "inSlope")]
    in_slope: f64,
    #[serde(rename = "outSlope")]
    out_slope: f64,
    #[serde(rename = "tangentMode")]
    _tangent_mode: i32,
    #[serde(rename = "weightedMode", default)]
    weighted_mode: u32,
    #[serde(rename = "inWeight", default)]
    _in_weight: f64,
    #[serde(rename = "outWeight", default)]
    _out_weight: f64,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Curve {
    #[serde(rename = "serializedVersion")]
    version: u32,
    #[serde(rename = "m_Curve")]
    keys: Vec<Key>,
    #[serde(rename = "m_PreInfinity")]
    pre: i32,
    #[serde(rename = "m_PostInfinity")]
    post: i32,
    #[serde(rename = "m_RotationOrder")]
    _rotation_order: i32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    #[serde(rename = "serializedVersion", default)]
    version: Option<u32>,
    #[serde(default)]
    flags: u32,
    curve: Curve,
    attribute: String,
    path: Option<String>,
    #[serde(rename = "classID")]
    class_id: u32,
    script: Reference,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    #[serde(rename = "fileID")]
    file_id: i64,
}

impl Curve {
    fn validate(&self, name: &str) -> Result<(), String> {
        if self.version != 2 || ![2, 0].contains(&self.pre) || ![2, 0].contains(&self.post) {
            return Err(format!(
                "{name}: unsupported curve version or extrapolation (only constant supported)"
            ));
        }
        if self.keys.is_empty() || self.keys.len() > 100_000 {
            return Err(format!("{name}: invalid key count"));
        }
        for k in &self.keys {
            if !k.time.is_finite()
                || !k.value.is_finite()
                || k.time < 0.0
                || k.in_slope.is_nan()
                || k.out_slope.is_nan()
            {
                return Err(format!("{name}: invalid key number"));
            }
            if k.version != 3 || k.weighted_mode != 0 {
                return Err(format!("{name}: only version3 unweighted keys supported"));
            }
        }
        if self.keys.windows(2).any(|p| p[1].time <= p[0].time) {
            return Err(format!("{name}: times must strictly increase"));
        }
        Ok(())
    }
    pub(crate) fn sample(&self, time: f64) -> f64 {
        if time <= self.keys[0].time {
            return self.keys[0].value;
        }
        if time >= self.keys.last().unwrap().time {
            return self.keys.last().unwrap().value;
        }
        let j = self.keys.partition_point(|k| k.time <= time);
        let a = &self.keys[j - 1];
        let b = &self.keys[j];
        if a.out_slope.is_infinite() || b.in_slope.is_infinite() {
            return a.value;
        }
        let dt = b.time - a.time;
        let u = (time - a.time) / dt;
        (2.0 * u.powi(3) - 3.0 * u * u + 1.0) * a.value
            + (u.powi(3) - 2.0 * u * u + u) * dt * a.out_slope
            + (-2.0 * u.powi(3) + 3.0 * u * u) * b.value
            + (u.powi(3) - u * u) * dt * b.in_slope
    }
}

fn number(v: &Value, k: &str) -> Result<f64, String> {
    v.get(k)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing numeric {k}"))
}
fn known_fields(v: &Value, names: &[&str]) -> Result<(), String> {
    let map = v.as_mapping().ok_or("expected mapping")?;
    for k in map.keys() {
        let key = k.as_str().ok_or("non-string field")?;
        if !names.contains(&key) {
            return Err(format!("unsupported field {key}"));
        }
    }
    Ok(())
}

pub fn parse_clip(text: &str) -> Result<Clip, String> {
    // Unity text assets may start with a UTF-8 BOM before the YAML directive.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.len() > 64 * 1024 * 1024 {
        return Err("clip exceeds 64 MiB".into());
    }
    let mut yaml = String::new();
    let mut docs = 0;
    for line in text.lines() {
        if line.starts_with('%') {
            if !line.starts_with("%YAML 1.1") && !line.starts_with("%TAG !u! tag:unity3d.com,2011:")
            {
                return Err("unsupported YAML directive".into());
            }
            continue;
        }
        if line.starts_with("---") {
            docs += 1;
            if !line.starts_with("--- !u!74 &") && line != "---" {
                return Err("expected AnimationClip class74".into());
            }
            yaml.push_str("---\n");
        } else {
            yaml.push_str(line);
            yaml.push('\n');
        }
    }
    if docs > 1 {
        return Err("only one AnimationClip document supported".into());
    }
    let doc: Value = serde_yaml_ng::from_str(&yaml).map_err(|e| format!("invalid YAML: {e}"))?;
    known_fields(&doc, &["AnimationClip"])?;
    let d = doc.get("AnimationClip").ok_or("missing AnimationClip")?;
    known_fields(
        d,
        &[
            "m_ObjectHideFlags",
            "m_CorrespondingSourceObject",
            "m_PrefabInstance",
            "m_PrefabAsset",
            "m_Name",
            "serializedVersion",
            "m_Legacy",
            "m_Compressed",
            "m_UseHighQualityCurve",
            "m_RotationCurves",
            "m_CompressedRotationCurves",
            "m_EulerCurves",
            "m_PositionCurves",
            "m_ScaleCurves",
            "m_FloatCurves",
            "m_PPtrCurves",
            "m_SampleRate",
            "m_WrapMode",
            "m_Bounds",
            "m_ClipBindingConstant",
            "m_AnimationClipSettings",
            "m_EditorCurves",
            "m_EulerEditorCurves",
            "m_HasGenericRootTransform",
            "m_HasMotionFloatCurves",
            "m_Events",
        ],
    )?;
    if ![6.0, 7.0].contains(&number(d, "serializedVersion")?) {
        return Err("only text AnimationClip versions6/7 supported".into());
    }
    for k in [
        "m_Legacy",
        "m_Compressed",
        "m_HasGenericRootTransform",
        "m_HasMotionFloatCurves",
    ] {
        if number(d, k)? != 0.0 {
            return Err(format!("unsupported {k}"));
        }
    }
    for k in [
        "m_RotationCurves",
        "m_CompressedRotationCurves",
        "m_EulerCurves",
        "m_PositionCurves",
        "m_ScaleCurves",
        "m_PPtrCurves",
        "m_Events",
    ] {
        if !d
            .get(k)
            .and_then(Value::as_sequence)
            .ok_or_else(|| format!("missing array {k}"))?
            .is_empty()
        {
            return Err(format!("unsupported nonempty {k}"));
        }
    }
    let settings = d
        .get("m_AnimationClipSettings")
        .ok_or("missing clip settings")?;
    known_fields(
        settings,
        &[
            "serializedVersion",
            "m_AdditiveReferencePoseClip",
            "m_AdditiveReferencePoseTime",
            "m_StartTime",
            "m_StopTime",
            "m_OrientationOffsetY",
            "m_Level",
            "m_CycleOffset",
            "m_HasAdditiveReferencePose",
            "m_LoopTime",
            "m_LoopBlend",
            "m_LoopBlendOrientation",
            "m_LoopBlendPositionY",
            "m_LoopBlendPositionXZ",
            "m_KeepOriginalOrientation",
            "m_KeepOriginalPositionY",
            "m_KeepOriginalPositionXZ",
            "m_HeightFromFeet",
            "m_Mirror",
        ],
    )?;
    for k in [
        "m_HasAdditiveReferencePose",
        "m_Mirror",
        "m_CycleOffset",
        "m_LoopBlend",
        "m_OrientationOffsetY",
        "m_Level",
    ] {
        if number(settings, k)? != 0.0 {
            return Err(format!("unsupported clip setting {k}"));
        }
    }
    let start = number(settings, "m_StartTime")?;
    let stop = number(settings, "m_StopTime")?;
    if !start.is_finite()
        || !stop.is_finite()
        || start < 0.0
        || stop < start
        || stop - start > 300.0
    {
        return Err("invalid clip range (maximum 300 seconds)".into());
    }
    let bindings: Vec<Binding> = serde_yaml_ng::from_value(
        d.get("m_FloatCurves")
            .ok_or("missing m_FloatCurves")?
            .clone(),
    )
    .map_err(|e| format!("invalid float curves: {e}"))?;
    if bindings.is_empty() || bindings.len() > 140 {
        return Err("invalid float curve count".into());
    }
    let table = super::tables();
    let mut curves = BTreeMap::new();
    for b in bindings {
        if b.version.is_some_and(|v| v != 2) || b.flags != 0 {
            return Err("unsupported binding version/flags".into());
        }
        if b.class_id != 95
            || b.path.as_deref().is_some_and(|p| !p.is_empty())
            || b.script.file_id != 0
        {
            return Err(format!(
                "{}: expected Animator muscle/goal binding",
                b.attribute
            ));
        }
        let goal = ["Root", "LeftHand", "RightHand", "LeftFoot", "RightFoot"]
            .iter()
            .any(|prefix| {
                ["T.x", "T.y", "T.z", "Q.x", "Q.y", "Q.z", "Q.w"]
                    .iter()
                    .any(|s| b.attribute == format!("{prefix}{s}"))
            });
        if !table.muscle_names.contains(&b.attribute) && !goal {
            return Err(format!("unknown muscle/goal {}", b.attribute));
        }
        b.curve.validate(&b.attribute)?;
        if curves.insert(b.attribute.clone(), b.curve).is_some() {
            return Err(format!("duplicate curve {}", b.attribute));
        }
    }
    Ok(Clip {
        name: d
            .get("m_Name")
            .and_then(Value::as_str)
            .ok_or("missing clip name")?
            .into(),
        start,
        stop,
        loop_time: number(settings, "m_LoopTime")? != 0.0,
        curves,
    })
}
