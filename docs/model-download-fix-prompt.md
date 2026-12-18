# Dueting Rust 앱 모델 받기 실패 수정

## 위치
- 저장소: `/Users/kayb.park/github/Dueting` (main)
- 수정 대상 브랜치: `origin/rust-mac` (앱 번들 빌드 소스, 릴리즈 태그 `v2.0.0-preview.1`)
- 대상 파일: `native/speech/src/assets.rs` 의 `Model::prepare()`
  - 모델 목록·크기·SHA-256: `native/speech/src/catalog.rs`
  - 호출 경로: `native/speech/src/lib.rs` `run(job="prepare")`

## 증상
- 앱에서 "모델 받기"를 눌러도 가중치(`.safetensors`)가 받아지지 않음.
- 모델 폴더(`~/Library/Application Support/Dueting Rust/Models`)에 config/tokenizer 등 작은 파일 10개만 존재(모두 `catalog.rs` 의 크기·SHA-256과 일치). 가중치와 임시 파일은 없음.

## 원인 (재현 확인됨)
`prepare()` 의 reqwest 클라이언트가 `.timeout(45s)` 를 사용. 이는 응답 헤더뿐 아니라 본문 전체 수신 시간에 걸리는 제한임.

- 기본 품질 `high` → Cohere 4.29GB, Qwen 4.22GB + 478MB 다운로드 필요
- 이 PC 실측 속도 약 11.6MB/s → 4GB 파일은 45초에 약 520MB만 받고 중단 (`curl -m 45` 로 재현)
- 실패 시 임시 파일을 삭제하고 처음부터 다시 받음 (Range 이어받기 없음)

## 요구사항
1. 전체 수신 시간 제한을 없애고, 데이터가 실제로 멈췄을 때만 실패하도록 변경 (`reqwest` 0.12 `read_timeout` 등). connect timeout은 유지.
2. Range 이어받기 지원 (서버가 `206` / `Content-Range` 를 지원하는 경우). 미지원이면 안전하게 처음부터 다시 받음.
3. 기존 보안·검증 유지:
   - `https_only`, 고정 owner/name/revision URL, symlink 거부, `NamedTempFile` + persist
   - 최종 크기와 SHA-256 검증. 불일치 시 부분 파일을 재사용하지 말 것
   - 이미 받은 작은 파일 10개는 다시 받지 않음
4. 네트워크 없는 단위 테스트 추가/수정 (이어받기 병합, 206이 아닌 응답, 해시/크기 불일치, 취소 처리).
5. 최소 변경. 무관한 리팩터링·포맷 변경 금지.

## 검증 근거 (사내 Mac 실측)
- 프록시 없음(`NO_PROXY`만 설정). DNS 0.02s, TCP 0.03s, TLS 0.04s, `huggingface.co` HTTP 200.
- 가중치 URL은 `302` 또는 `307` 로 `us.aws.cdn.hf.co` 리다이렉트. Range 요청 시 `206` + `Content-Range` 정상(4.29GB/4.22GB/478MB 모두). CDN 차단 아님.
- Range 없이 65초 지속 다운로드: 68MB 수신, 중간 정지 없음(`curl 28`은 `--max-time 65`에 의한 정상 종료). 45초 넘게 전송이 끊기지 않음.

## PC 제약
- macOS arm64, Rust 툴체인 미설치 (`cargo`/`rustc` 없음) → 필요 시 설치
- 가능하면 `native/` 에서 `cargo test -p dueting-speech` 실행 결과 보고. 못 하면 이유 명시

## 보고 형식
변경 파일, diff 요약, 검증 명령과 결과, 남은 불확실성.
