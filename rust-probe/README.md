# Apple Silicon 로컬 전사 실험

M2에서 한국어 음성 한 구간을 두 Rust 프로그램 모드로 차례로 전사합니다. 이 코드는 macOS에서 아직 빌드하거나 실행하지 않았습니다. Dueting 앱은 이 폴더를 사용하지 않으며 앱 설치에 Rust나 이 폴더의 Git 의존성이 필요하지 않습니다.

## 준비

Apple Silicon용 Rust 1.100 이상과 Xcode의 Metal 컴파일러가 필요합니다. `xcrun -f metal`과 `xcrun -f metallib`로 확인하세요. 최초 빌드는 GitHub 및 crates.io 접근이 필요합니다. 사내망 등에서는 연결 가능한 신뢰할 수 있는 같은 환경의 Mac에서 먼저 빌드하고 모델을 준비하세요.

두 저장소에서 각각 **원본 모델**을 별도 폴더에 받으세요. 앱에서 받는 MLX 8비트 폴더와 호환되지 않습니다.

| 저장소 | 필요한 파일 |
| --- | --- |
| [CohereLabs/cohere-transcribe-2.0](https://huggingface.co/CohereLabs/cohere-transcribe-2.0/tree/main) | `model.safetensors`, `config.json`, `processor_config.json`, `tokenizer.json`, `alignment_tokenizer/tokenizer.json` |
| [Qwen/Qwen3-ASR-1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B/tree/main) | 두 개의 `model-*.safetensors`, `model.safetensors.index.json`, `config.json`, `tokenizer_config.json`, `merges.txt`, `vocab.json` |

모델 원본 용량은 합계 약 9 GB입니다. Cohere는 불러올 때 Q8로 변환합니다. Qwen은 원본 가중치로 실행하고, 로더가 요구하는 `tokenizer.json`이 없으면 한국어 지정용 토크나이저를 임시 폴더에서 구성합니다. 이 구성의 정확도와 두 모델의 실제 메모리 사용량은 기기에서 확인해야 합니다.

## 측정

이 폴더에서 실행합니다. 두 모델에 동일한 **30초 이하, 16 kHz 모노 16비트 PCM WAV**를 지정하세요.

```zsh
cargo build --release
./run.zsh "$HOME/Models/cohere-transcribe-2.0" "$HOME/Models/Qwen3-ASR-1.7B" "$HOME/sample.wav"
```

실행 중 모델 다운로드와 서버 호출은 없습니다. 첫 프로세스를 종료한 뒤 두 번째 모델을 올립니다. 전사문은 표준 출력으로만 보내며 측정값은 표준 오류로 보냅니다. macOS의 `/usr/bin/time -l`에서 `real`은 전체 경과 시간, `maximum resident set size`는 최대 상주 메모리 바이트입니다. 이 수치는 GPU 메모리 전체를 나타내지 않습니다. 각 텍스트를 직접 원음과 대조하고 동일 파일로 여러 번 측정하세요.

개별 실행도 가능합니다.

```zsh
./target/release/dueting-probe cohere "$HOME/Models/cohere-transcribe-2.0" "$HOME/sample.wav"
./target/release/dueting-probe qwen "$HOME/Models/Qwen3-ASR-1.7B" "$HOME/sample.wav"
```

[Cohere Rust 엔진](https://github.com/tyrchen/cohere-transcribe-rs/tree/4f4a7fc845ad36a4a1f572b8f70180268fba8d51)은 한국어 `Clean` 모드로 실행합니다. [Qwen Rust 엔진](https://github.com/alan890104/qwen3-asr-rs)은 Candle Metal을 사용합니다. 이 실험은 장시간 구간 분할, 자동 대조, 편집 기능을 제공하지 않습니다.
