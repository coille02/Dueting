# Dueting 1.1

Apple Silicon 맥에서 같은 회의 음성을 두 번 전사하고 차이가 있는 구간을 원음과 비교하는 앱입니다. 마이크 직접 녹음과 기존 파일 가져오기를 지원합니다. 녹음 종료 후 전사를 시작합니다.

전사문과 모델별 인식 원문은 Mac에 Markdown으로 자동 저장됩니다. 회의록 편집, 사내 모델로 초안 작성·수정, Jira 마크업 미리보기와 선택적 이슈 등록을 지원합니다. **[회의록과 Jira·n8n 설정 안내](docs/Publishing.md)** 에서 화면 예시와 연결 절차를 확인하세요. Jira 전송과 바로 등록은 처음에는 꺼져 있습니다.

| 실행 경로 | 구성 | 확인 범위 |
|---|---|---|
| [설치형 앱](Install.command) | Swift, AppKit, WebKit, Python MLX Audio | Linux에서 실제 음성인식과 UI 모의 동작을 검증했습니다. macOS 빌드, 마이크, 키체인, 사내 API는 현장 확인이 필요합니다. |
| [Rust 전사 실험](rust-probe/README.md) | Rust, Metal, Candle | Python 없이 두 모델을 비교하기 위한 독립 CLI입니다. macOS 빌드와 M2 실행은 미검증입니다. |
| [문자 오류율 계산](tools/cer.rs) | Rust 표준 라이브러리 | 사람의 정답 문장과 후보별 오류를 비교합니다. Linux에서 실행했습니다. |

## 내부 맥에 설치하기

macOS 14 이상 Apple Silicon과 Xcode Command Line Tools가 필요합니다. Rosetta 터미널은 피하세요. Python 3.12가 있으면 그대로 사용합니다. 없으면 설치되어 있는 uv 또는 Homebrew로 Python을 받습니다. 설치 파일을 더블 클릭하거나 저장소 최상위 폴더에서 아래 명령을 실행하세요.

```sh
zsh Install.command
```

명령어 도구가 없는 맥에서는 먼저 `xcode-select --install`을 실행하고 설치를 마친 뒤 다시 시도하세요. 로컬 소스에서 컴파일하고 임시 서명한 `~/Applications/Dueting.app`을 설치합니다. 기존 앱을 업데이트할 때는 먼저 종료하세요. 앱 아이콘에서 다시 실행할 수 있습니다.

1. **모델 받기**를 눌러 선택한 두 모델을 준비합니다. 모델을 받을 때 인터넷 연결이 필요합니다. 차단된 망에서는 아래의 오프라인 준비 절차를 사용하세요.
2. **설정**에서 기본 언어와 용어집을 정합니다. 한국어 회의라면 한국어를 선택하고 제품명·약어·고유명사를 쉼표나 줄바꿈으로 구분합니다. Qwen이 앞쪽 용어 중 최대 120바이트를 힌트로 사용합니다.
3. **녹음 시작**으로 기본 마이크를 허용하고 회의를 녹음합니다. 또는 **파일 가져오기**로 오디오나 비디오를 선택합니다. 마이크 녹음에는 시스템 출력이 별도 트랙으로 들어가지 않습니다.
4. **두 모델로 전사**를 실행합니다. 같은 16 kHz 모노 신호에서 짧은 휴지 구간을 우선으로 최대 약 27초씩 나눕니다. 모델 A를 해제한 뒤 B를 실행합니다. 한쪽이 실패하면 가능한 결과를 남깁니다.
5. **재확인** 필터에서 시간 버튼으로 원음을 듣고 A 또는 B를 확정하거나 직접 수정합니다. 수정 창의 **수정 확정**을 눌러야 저장됩니다. 일치 표시가 진위를 보증하지 않습니다.
6. 필요할 때 **사내 AI로 대조**를 요청합니다. 설정 방법은 다음 절을 참고하세요. TXT는 선택 문장, Markdown은 시간과 재확인 표시, SRT는 구간 자막, JSON은 양쪽 원문과 수정 결과를 포함합니다. 재전사하기 전에 보관할 수정본은 내보내세요.

### 모델 선택

| 설정 | A | B | 두 가중치 합계 |
|---|---|---|---:|
| 정확도 우선 · 기본 | Cohere Transcribe 2 | Qwen3-ASR 1.7B | 약 5.04 GB |
| 균형 | Cohere Transcribe 2 | Qwen3-ASR 0.6B | 약 3.58 GB |
| 경량 | Cohere Transcribe 2 Nano | Qwen3-ASR 0.6B | 약 1.58 GB |

모두 MLX 8비트 변환본입니다. 표의 용량은 디스크 기준이며 실행 중 메모리는 달라집니다. 앱과 Python 환경, 모델 보조 파일, 녹음과 WAV 변환본 공간을 별도로 확보하세요. 메모리 압박이 큰 맥에서는 경량 조합부터 시험하세요.

## 사내 API 연결

**설정 → 사내 LLM 대조**에서 서버의 HTTPS 기본 URL을 입력한 뒤 API 키를 등록하세요. 기본 URL은 OpenAI 호환 클라이언트의 `base_url` 값입니다. 앱에서 `/chat/completions`를 붙이므로 경로를 중복해서 넣지 마세요. 주소·키는 저장소에 포함하지 않습니다.

- 등록한 키는 URL별로 macOS 키체인에 저장됩니다. 사용자 설정과 용어집은 맥의 사용자 환경설정에 저장됩니다.
- 기본 대조 모델은 `DeepSeek-V4.1-Flash-NVFP4`입니다. `GLM-5.3-NVFP4`, `GLM-5.3-Flash-NVFP4`도 선택할 수 있습니다. 한 번에 하나만 호출합니다. **모델 목록 관리**에서 직접 추가·삭제하거나 서버 목록을 조회하고 원하는 모델만 추가할 수 있습니다.
- **연결 테스트**는 합성 문장으로 인증, 선택 모델 접근, JSON 형식을 확인합니다. 인증서 오류가 나면 필요한 사내 루트 CA를 PEM으로 추가하세요. 연결은 HTTPS 직접 접속을 사용하며 리디렉션을 따라가지 않습니다.
- 셸에 키가 있다면 환경 변수 두 개를 함께 지정해 실행할 수도 있습니다. 앱이 이미 실행 중이면 먼저 종료하세요. 아래의 주소와 기존 키 변수명은 예시입니다.

```sh
DUETING_BASE_URL="https://ai.example.com/v1" DUETING_API_KEY="$MY_API_KEY" \
  "$HOME/Applications/Dueting.app/Contents/MacOS/Dueting"
```

로컬 전사와 직접 작성에는 사내 인증 정보가 필요 없습니다. AI 회의록 초안 작성은 확인 후 선택 전사문 전체와 요청을, 수정은 작성 중인 회의록과 요청을 보냅니다. 별도 확인 후 대조를 요청하면 검토 가능한 불일치 구간의 두 원문과 용어집 전체가 선택한 사내 서버로 전달됩니다. 이미 직접 확정한 구간과 일치 구간, 한쪽만 인식한 구간, 숫자·단위나 부정 표현이 다르다고 규칙으로 감지한 구간은 제외합니다. 규칙이 모든 민감 정보나 의미 차이를 찾지는 못합니다. 사내 전송이 허용된 내용인지 먼저 확인하세요.

모델은 A 또는 B를 추천하거나 판단을 보류합니다. 새 문장을 임의로 채워 넣지 않습니다. 대조 전이나 보류 시에는 A를 우선 표시하며 A가 비었으면 B를 씁니다. 재대조 도중 오류가 나면 기존 추천을 보존합니다. 응답 원문과 API 키는 오류창이나 전사문에 넣지 않습니다.

## 오프라인 설치

외부 연결이 가능한 동일한 macOS 버전의 Apple Silicon 맥에서, 압축을 푼 폴더 안에서 아래 명령을 실행하세요. 설치 대상에는 Apple 명령어 도구와 ARM64 Python 3.12가 필요합니다.

```sh
python3.12 -m pip download --only-binary=:all: -r requirements.txt -d wheels
python3.12 -m venv .venv
.venv/bin/python3 -m pip install --no-index --find-links wheels -r requirements.txt
.venv/bin/python3 FetchModels.py --quality high --dest Models
```

`wheels`와 `Models`를 회사에서 허용하는 방식으로 옮기세요. 두 폴더는 Git에서 제외됩니다. 내부 맥에서는 소스 최상위에서 다음을 실행합니다.

```sh
zsh Install.command --offline --no-open
python3.12 FetchModels.py --quality high --verify --dest Models
open "$HOME/Applications/Dueting.app"
```

**설정 → 모델 폴더 → 선택**에서 두 모델 하위 디렉터리가 든 `Models`를 선택합니다. 검증 스크립트는 가중치의 SHA-256과 필수 파일 구성을 확인합니다. 모델만 별도로 준비할 때는 Windows나 Linux의 Python 3.12에서도 `FetchModels.py`를 사용할 수 있습니다. Python 가상 환경에서 `huggingface-hub==2.7.0`과 `socksio==1.0.0`을 먼저 설치하세요. 사내 PyPI 미러는 설치 전에 셸의 `PIP_INDEX_URL` 등으로 지정할 수 있습니다.

## 저장과 삭제

기본 데이터 폴더는 `~/Library/Application Support/Dueting`입니다. Sessions 아래에 전사문, 편집 결과, 파형과 변환한 WAV가 저장됩니다. 마이크 녹음은 원본 M4A도 보관합니다. 변환 WAV는 시간당 약 115 MB입니다. 전사문과 녹음은 앱 자체로 암호화하지 않습니다. 처음 전사할 때 첫 구간과 이후 다섯 구간 단위로 중간 저장합니다. 중단 후 다시 전사하면 처음부터 계산합니다.

앱의 휴지통 버튼은 선택한 기록 폴더를 휴지통으로 옮깁니다. 가져온 외부 파일과 따로 내보낸 문서는 남습니다. 입력을 바꾸기 전에는 키체인의 이전 주소 키를 필요에 따라 삭제하세요. 녹음 권한과 사내 데이터 취급 기준을 확인하세요.

## 검증 및 현장 평가

```sh
zsh Install.command --verify
"$HOME/Library/Application Support/Dueting/venv/bin/python3" -B -m unittest discover -s tests -v
```

첫 명령은 앱 서명과 Python·FFmpeg 실제 변환, MLX GPU 연산을 확인합니다. 모델 다운로드나 사내 API 연결은 하지 않습니다. 화면 모의 테스트는 개발 환경에서 Playwright와 Chromium 설치 후 `python3 tests/ui_check.py`로 실행합니다.

동일한 짧은 녹음과 사람이 작성한 기준문으로 전사 품질을 비교하세요. 다음 도구는 결과 전문을 출력하지 않고 문자 오류율(CER)을 계산합니다. 공백과 일부 문장부호는 제외하고 숫자와 대소문자는 구분합니다. 입력은 UTF-8 일반 텍스트입니다. 긴 회의는 대표 구간으로 잘라 평가하세요.

```sh
rustc --edition 2021 -O tools/cer.rs -o /tmp/dueting-cer
/tmp/dueting-cer reference.txt cohere.txt qwen.txt reviewed.txt
```

**현장 검증 순서**는 한국어 20초 직접 녹음, 파일 가져오기, 숫자와 부정 표현 비교, 원음 재생, 수동 확정, 앱 재실행 후 복구, 합성 문장 API 테스트, 허용된 회의 일부의 AI 대조입니다. 동일한 문장을 Rust 실험에서도 전사해 품질, 시간, 메모리를 비교한 뒤 전환 여부를 결정하세요.

### 추가 검증

실제 사내 서비스에 연결하지 않고 모델 목록과 문서 변환, 전송 경계를 검사할 수 있습니다. JavaScript 단위 검사는 Node.js, 화면 검사는 Playwright와 Chromium을 설치한 개발 환경에서 실행합니다. Swift 파일 검사는 macOS 명령어 도구가 필요합니다.

```sh
node --test tests/documents.test.js
python3 tests/model_list_check.py
python3 tests/publishing_check.py
xcrun swiftc -swift-version 5 mac/Support.swift mac/LocalMarkdown.swift tests/LocalMarkdownTest.swift -o /tmp/dueting-md-test && /tmp/dueting-md-test
```

### 참고 자료

- [Cohere Transcribe 2 모델과 지원 언어](https://docs.cohere.com/v2/docs/transcribe)
- [Qwen3-ASR 1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B)
- [Cohere Transcribe 2 MLX 8bit](https://huggingface.co/mlx-community/cohere-transcribe-2.0-8bit)
- [Qwen3-ASR MLX 8bit](https://huggingface.co/mlx-community/Qwen3-ASR-1.7B-8bit)
- [MLX Audio](https://github.com/Neywa-Labs/mlx-audio)
- [Tauri 2 macOS 개발 환경](https://v2.tauri.app/start/prerequisites/)
