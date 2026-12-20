use super::{Decoder, Engine, Job, Language, Result, assets, koasr};
use cohere_transcribe::{EngineConfig, Precision, TranscribeEngine, TranscriptMode};
use objc2::rc::autoreleasepool;

// Drain temporary Objective-C objects after loading and each segment, even for long meetings.
pub(super) fn load(job: &Job) -> Result<Decoder> {
    let config = assets::validate(&job.root)?;
    autoreleasepool(|_| -> Result<Decoder> {
        match job.engine {
            Engine::A => {
                let language = job.language;
                if config["encoder_config"]["hidden_size"] == 768 {
                    let stage = koasr::stage(&job.root, &config)?;
                    let root = stage.as_ref().map_or(job.root.as_path(), |d| d.path());
                    // from_local reads both tokenizers and uploads the weights before returning.
                    return cohere(root, "nano", Precision::Bf16, language);
                }
                let q8 = cohere(&job.root, "full", Precision::Q8, language)?;
                let root = job.root.clone();
                Ok(super::retry_empty_q8(q8, move || {
                    autoreleasepool(|_| cohere(&root, "full", Precision::Bf16, language))
                }))
            }
            Engine::B => {
                let stage = assets::stage_qwen(&job.root)?;
                let device = qwen3_asr::best_device();
                if !device.is_metal() {
                    return Err("Qwen용 Metal 장치를 열 수 없습니다.");
                }
                let engine = qwen3_asr::AsrInference::load(stage.path(), device)
                    .map_err(|_| "Qwen을 불러올 수 없습니다. 원본 모델과 토크나이저 파일, 여유 메모리를 확인해 주세요.")?;
                // AsrInference::load has read the weights and tokenizer completely.
                drop(stage);
                let language = job.language;
                Ok(Box::new(move |samples| {
                    autoreleasepool(|_| {
                        let options = qwen3_asr::TranscribeOptions::default();
                        let options = match language {
                            Language::Ko => options.with_language("Korean"),
                            Language::En => options.with_language("English"),
                            Language::Auto => options,
                        };
                        engine.transcribe_samples(samples, options)
                            .map(|result| assets::qwen_text(&result.text))
                            .map_err(|_| "Qwen 전사 실패. 여유 메모리를 확인하거나 0.6B 모델을 선택하세요.")
                    })
                }))
            }
        }
    })
}

fn cohere(
    root: &std::path::Path,
    model: &'static str,
    precision: Precision,
    language: Language,
) -> Result<Decoder> {
    let cfg = EngineConfig::default()
        .with_model(model)
        .with_precision(precision)
        .with_progress(false);
    let mut engine = TranscribeEngine::from_local(root, cfg)
        .map_err(|_| "전사 모델을 불러올 수 없습니다. 원본 모델, 두 토크나이저와 Metal 지원을 확인해 주세요.")?;
    let mut options = cohere_transcribe::TranscribeOptions::default();
    options.language = match language {
        Language::Ko => cohere_transcribe::Language::Ko,
        Language::En => cohere_transcribe::Language::En,
        Language::Auto => cohere_transcribe::Language::Auto,
    };
    options.mode = TranscriptMode::Clean;
    options.timestamps = false;
    Ok(Box::new(move |samples| {
        autoreleasepool(|_| {
            engine
                .transcribe_samples_16k(samples, &options)
                .map(|result| result.text)
                .map_err(|_| "전사에 실패했습니다. 여유 메모리와 모델 파일을 확인하세요.")
        })
    }))
}
