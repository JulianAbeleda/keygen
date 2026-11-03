//! Filesystem boundary for the pure converter library.
use std::{fs, io::Write, path::PathBuf};

fn main() {
    if let Err(e) = run() {
        eprintln!("keygen-motion: {e}");
        std::process::exit(2);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 || args[0] != "convert" {
        return Err("usage: keygen-motion convert INPUT.anim --output OUTPUT.json --mode fk-reference [--fps 30]".into());
    }
    let input = PathBuf::from(&args[1]);
    let mut output = None;
    let mut fps = 30;
    let mut mode = None;
    let mut i = 2;
    while i < args.len() {
        let value = args.get(i + 1).ok_or("option requires a value")?;
        match args[i].as_str() {
            "--output" => output = Some(PathBuf::from(value)),
            "--fps" => fps = value.parse().map_err(|_| "invalid fps")?,
            "--mode" => mode = Some(value.as_str()),
            other => return Err(format!("unknown option {other}")),
        }
        i += 2;
    }
    if mode != Some("fk-reference") {
        return Err("explicit --mode fk-reference required: body/root and IK goals are retained but not applied".into());
    }
    let output = output.ok_or("--output required")?;
    if fs::metadata(&input).map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
        return Err("input exceeds64MiB".into());
    }
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let clip = keygen_humanoid::parse_clip(&text)?;
    let motion = keygen_humanoid::convert(&clip, fps)?;
    let encoded = serde_json::to_vec(&motion).map_err(|e| e.to_string())?;
    // Refuse to overwrite an input or previous result; no partial output on validation failure.
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&output)
        .map_err(|e| e.to_string())?;
    file.write_all(&encoded).map_err(|e| e.to_string())?;
    println!(
        "converted {}: {} frames, {} bones -> {}",
        motion.name,
        motion.frames.len(),
        motion.bones.len(),
        output.display()
    );
    for limitation in &motion.limitations {
        eprintln!("scope: {limitation}");
    }
    Ok(())
}
