# Dueting Rust 2.0.0 · Apple Silicon 테스트판

회의를 Mac 마이크로 녹음하거나 기존 파일을 가져와 같은 구간을 두 모델로 전사합니다. 원음과 두 문장을 비교하며 고친 결과를 로컬에 저장할 수 있습니다. 사내 LLM 대조와 회의록 작성, Jira 및 n8n 연결은 선택 사항입니다.

## 설치

[Dueting-Rust-2.0.0-arm64.dmg](https://github.com/coille02/Dueting/releases/download/v2.0.0-preview.1/Dueting-Rust-2.0.0-arm64.dmg) · [SHA256SUMS.txt](https://github.com/coille02/Dueting/releases/download/v2.0.0-preview.1/SHA256SUMS.txt) · [빌드 및 검증 기록](https://github.com/coille02/Dueting/actions/runs/49758414093) · [빌드 소스](https://github.com/coille02/Dueting/commit/7d03cb023fde1ee319aa6d844ab827a3daabcefd)

DMG의 SHA-256은 `df568c2491b9420b6b30bf2f512361e9e08df2f5f5ca061e4054f882de28f391`입니다.

1. **macOS 15 이상인 Apple Silicon Mac**에서 위 DMG와 SHA256SUMS.txt를 같은 폴더에 받습니다. [Releases](https://github.com/coille02/Dueting/releases/tag/v2.0.0-preview.1)의 Assets에서도 받을 수 있습니다.
2. 두 파일을 받은 폴더에서 `shasum -a 256 -c SHA256SUMS.txt`로 DMG가 일치하는지 확인합니다. DMG를 열고 **Dueting Rust.app**을 **Applications**에 복사합니다. 설치한 Mac에는 Python, Node.js, Rust 개발 도구가 필요 없습니다.
3. Apple Developer ID 서명과 공증을 받지 않은 임시 서명 빌드입니다. 회사의 설치 정책을 따르세요. 미확인 개발자 경고가 뜨면 출처와 무결성을 확인한 후 [Apple 설치 안내](https://support.apple.com/ko-kr/102445)를 참고하세요.
4. 기존 1.1과 별도 앱으로 실행됩니다. 1.1용 `Install.command`는 이번 DMG 설치에 사용하지 않습니다. 기존 기록과 키체인 항목은 자동 이전되지 않습니다.

## 첫 회의로 확인하기

**설정 → 로컬 전사 모델**에서 조합을 고른 후 **모델 받기**를 누릅니다. 앱은 [고정된 모델 파일 목록](native/speech/src/catalog.rs)을 사용하고, 내려받은 파일의 SHA-256을 검사합니다. 모델은 설치 파일에 포함되지 않습니다.

| 조합 | A | B | 다운로드 합계 |
|---|---|---|---:|
| 경량 | Cohere Transcribe 2.0 Nano | Qwen3-ASR 0.6B | 약 2.80 GB |
| 균형 | Cohere Transcribe 2.0 | Qwen3-ASR 0.6B | 약 6.18 GB |
| 정확도 우선 · 초기 설정 | Cohere Transcribe 2.0 | Qwen3-ASR 1.7B | 약 9.00 GB |

모델 용량과 실행 중 메모리는 다릅니다. 여유 메모리가 적으면 경량부터 확인하세요. 두 엔진은 하나씩 실행합니다. 실제 정확도와 속도는 회의 녹음으로 비교해 보세요.

- **오프라인 준비** · 인터넷이 허용된 Mac에서 같은 버전으로 모델을 받은 뒤 `~/Library/Application Support/Dueting Rust/Models` 폴더만 복사합니다. 내부 Mac의 **설정 → 모델 폴더**에서 두 모델이 들어 있는 상위 폴더를 선택하고 **다시 확인**을 누릅니다. 원본 safetensors와 부속 파일이 필요합니다. 1.1용 MLX 변환본은 호환되지 않습니다.
- **녹음** · 30초 정도 숫자와 제품명이 들어간 예문을 마이크로 녹음한 뒤 저장합니다. Mac의 시스템 출력은 별도 트랙으로 수집하지 않습니다. 파일 가져오기도 같은 방식으로 시험할 수 있습니다.
- **대조** · 두 모델로 전사한 뒤 재확인 구간을 눌러 원음을 듣고 A, B 또는 직접 수정한 문장을 확정합니다. 다시 전사하면 수동 수정 내역이 교체될 수 있으니 중요한 결과는 먼저 내보내세요.
- **파일 확인** · 기록의 **Markdown** 버튼을 누릅니다. 전사문과 인식 결과가 있는 모델별 원문이 자동 생성됩니다. 회의록 편집기에서 저장하면 `회의록.md`도 같은 폴더에 생깁니다. 앱의 음원과 기록은 `~/Library/Application Support/Dueting Rust/Sessions`에 있습니다.

## 사내 기능은 필요할 때 켜세요

**설정 → 사내 LLM 대조**에서 HTTPS 기본 주소와 키를 등록합니다. 앱이 `/chat/completions`를 붙입니다. **연결 테스트**에는 회의 자료가 들어가지 않습니다.

새 서버를 등록하거나 **기본 목록 복원**을 누르면 대조와 회의록 작성에 **DeepSeek-V4.1-Flash-1214**를 기본으로 사용합니다. 초기 목록에는 DeepSeek-V4.1-Flash-NVFP4, GLM-5.3-NVFP4, GLM-5.3-Flash-NVFP4도 있습니다. 업데이트해도 서버별로 선택한 모델은 유지합니다. 기존 사용자는 **대조 · 회의록 모델**에서 1214를 선택할 수 있습니다.

빌드 5 이전 버전에서 업데이트하면 서버별 목록에 1214를 한 번만 추가합니다. 비어 있거나 500개가 찬 목록은 유지합니다. **모델 목록 관리**에서 직접 추가하거나 삭제할 수 있습니다. 서버가 `GET /models`를 지원하면 목록을 조회한 뒤 필요한 항목만 추가합니다.

원음은 로컬에서 처리합니다. AI 대조 시에는 검토할 문장과 용어집, 회의록 작성 시에는 선택한 전사문, 수정 시에는 초안과 지시를 확인 후 전송합니다. 용어집은 AI 대조 단계에 적용합니다.

처음에는 Jira가 꺼져 있습니다. 직접 연결 시에는 기본 주소, 프로젝트 키, 이슈 유형, 개인 액세스 토큰을 설정합니다. n8n 경유 시에는 추가로 n8n 기본 주소, 기존 인증 정보 ID 또는 Jira 토큰, 워크플로우 생성용 n8n API 키가 필요합니다. **워크플로우 생성**은 서버를 변경합니다. **연결 확인**은 프로젝트와 유형을 조회합니다. 첫 게시 전 Jira 마크업과 대상을 검토하세요. 바로 등록 버튼은 설정으로 따로 켭니다.

## 빌드와 검증

이 브랜치의 macOS 앱은 Tauri 2와 Rust, React 및 TypeScript로 구성합니다. 기존 문서 편집 화면 코드 일부를 빌드 시 함께 묶습니다. [전사 엔진](native/asr)도 Rust이며, 같은 앱 번들에서 별도 프로세스로 실행됩니다. `main`에는 기존 1.1을 유지합니다.

- GitHub Actions는 회의록 관련 Rust 코드와 편집기가 변경되면 모의 응답으로 숫자 검증과 오류 표시, 기존 초안 보존을 검사합니다. 사내 모델과 연결하지 않습니다.
- 이 검사를 통과한 `rust-mac` 푸시와 수동 실행에서 Apple Silicon 앱을 만듭니다. 다른 브랜치에서 같은 검사를 실행하면서 DMG도 만들려면 검사 대상 파일을 변경한 마지막 커밋 메시지에 `[build-mac]`을 넣습니다. 코드 변경 없이 다시 빌드하려면 `native/ci/build.txt` 값을 올려 푸시합니다. GitHub Actions 산출물은 14일간 보관합니다.
- 개발용 Apple Silicon Mac에서는 Xcode 및 Metal 도구, rustup, Node.js 24와 npm을 준비하고 루트에서 `MACOSX_DEPLOYMENT_TARGET=15.0 bash native/ci/build.sh`를 실행합니다. 전사 엔진 소스를 수정한 뒤에는 로컬 `native/.cached-asr/dueting-asr`를 비워 재빌드합니다.
- 패키징 단계에서 아키텍처, 의존 라이브러리, 임시 서명, 합성 WAV와 Markdown 저장, 잘못된 전사 요청 거부, 웹 화면의 Rust 초기 연결, DMG 무결성을 검사합니다. 실제 마이크와 Metal 모델 추론, 키체인과 사내망 연결은 현장 확인 항목입니다.
