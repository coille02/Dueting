//! Short-clip character error rate against a human reference, never model agreement.
use std::{env, fs, process};
fn normalized(s: &str) -> Vec<char> {
    s.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '.' | ',' | '!' | '?' | '。' | '，' | '？' | '！' | '"' | '“' | '”'
                )
        })
        .collect()
}
fn distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut next = prev.clone();
    for (i, x) in a.iter().enumerate() {
        next[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            next[j + 1] = (prev[j] + usize::from(x != y))
                .min(next[j] + 1)
                .min(prev[j + 1] + 1);
        }
        std::mem::swap(&mut prev, &mut next);
    }
    prev[b.len()]
}
fn run() -> Result<(), String> {
    let paths: Vec<_> = env::args_os().skip(1).collect();
    if paths.len() < 3 {
        return Err("사용법: cer reference.txt cohere.txt qwen.txt [reviewed.txt]".into());
    }
    let read = |p: &std::ffi::OsString| {
        let s = fs::read_to_string(p).map_err(|_| "UTF-8 텍스트 파일을 확인하세요.".to_string())?;
        let chars = normalized(s.trim_start_matches('\u{feff}'));
        if chars.len() > 16000 {
            return Err("짧은 샘플로 나눠 주세요. 파일당 최대 16,000자입니다.".to_string());
        }
        Ok(chars)
    };
    let reference = read(&paths[0])?;
    if reference.is_empty() {
        return Err("정답 문장이 비어 있습니다.".into());
    }
    for (i, p) in paths[1..].iter().enumerate() {
        let hypo = read(p)?;
        let edits = distance(&reference, &hypo);
        println!(
            "{}  CER {:.2}%  ({}/{}자)",
            ["Cohere", "Qwen", "검토본"].get(i).unwrap_or(&"추가 후보"),
            edits as f64 * 100. / reference.len() as f64,
            edits,
            reference.len()
        );
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        process::exit(2)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn d(a: &str, b: &str) -> usize {
        distance(&normalized(a), &normalized(b))
    }
    #[test]
    fn spacing() {
        assert_eq!(d("에어로스미스", "에어로 스미스."), 0)
    }
    #[test]
    fn korean_particle() {
        assert_eq!(d("콘서트의", "콘서트에"), 1)
    }
    #[test]
    fn numbers() {
        assert_eq!(d("15대", "50대"), 2);
        assert_eq!(d("GB", "Gb"), 1)
    }
    #[test]
    fn empty() {
        assert_eq!(d("가산", ""), 2);
        assert_eq!(d("", "서울"), 2)
    }
    #[test]
    fn missing_negation() {
        assert_eq!(d("안 한다", "한다"), 1)
    }
}
