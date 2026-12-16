//! Local codec smoke test. Run `cargo run --example check_import -- sample.m4a sample.mp3`.
use dueting_audio::{import, info};

fn main() -> Result<(), String> {
    let sources: Vec<_> = std::env::args_os().skip(1).collect();
    if sources.is_empty() {
        return Err("테스트할 음성 파일을 지정해 주세요.".into());
    }
    let folder = tempfile::tempdir().map_err(|_| "임시 폴더를 만들 수 없습니다.")?;
    for (i, source) in sources.iter().enumerate() {
        let output = folder.path().join(format!("{i}.wav"));
        import(std::path::Path::new(source), &output)?;
        let data = info(&output)?;
        let peaks = data["peaks"]
            .as_array()
            .ok_or("파형을 확인할 수 없습니다.")?;
        assert_eq!(peaks.len(), 240);
        assert!(data["duration"].as_f64().is_some_and(|s| s > 0.0));
        let peak = peaks.iter().filter_map(|v| v.as_f64()).fold(0.0, f64::max);
        println!("{}  {} s  peak {:.4}", i + 1, data["duration"], peak);
    }
    Ok(())
}
