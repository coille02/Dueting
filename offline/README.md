# Dueting 오프라인 모델 · 정확도 우선

Dueting Rust `v2.0.0-preview.1`의 **Cohere Transcribe 2.0**과 **Qwen3-ASR 1.7B**에 필요한 원본 13개 파일입니다. [앱 설치 파일](https://github.com/coille02/Dueting/releases/tag/v2.0.0-preview.1)은 별도입니다.

[모델 릴리스](https://github.com/coille02/Dueting/releases/tag/models-high-v1)에서 **Dueting-High.tar.001 ~ .005 다섯 개와 SHA256SUMS.txt**를 한 폴더에 받으세요. 하단의 Source code ZIP에는 모델이 들어 있지 않습니다. 내려받은 조각과 풀린 모델을 모두 보관하려면 약 19 GB의 여유 공간이 필요합니다.

## Mac에서 설치

터미널에서 여섯 파일이 있는 폴더로 이동한 뒤 아래 명령을 실행하세요. 새 폴더에만 풉니다. 같은 이름의 폴더가 있다면 다른 빈 작업 경로를 사용하세요.

```bash
shasum -a 256 -c SHA256SUMS.txt &&
mkdir Dueting-High &&
cat Dueting-High.tar.00[1-5] | tar -xf - -C Dueting-High &&
(cd Dueting-High && shasum -a 256 -c Dueting-High.sha256)
```

조각 5개와 모델 파일 13개가 모두 `OK`인지 확인합니다. Dueting의 **설정 → 로컬 전사 모델 → 정확도 우선**을 선택하고 **모델 폴더**에서 `Dueting-High/Models`를 지정한 뒤 **다시 확인**을 누릅니다. 앱의 모델 다운로드 단계를 건너뛸 수 있습니다.

## Windows에서 파일 준비

PowerShell에서 다음 명령으로 다섯 조각을 검증하세요. 7-Zip으로 `.001`을 열어 합친 TAR의 내용을 새 폴더에 풀거나 아래처럼 Windows 기본 도구를 사용합니다.

```powershell
foreach ($n in 1..5) {
    $name = 'Dueting-High.tar.{0:D3}' -f $n
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $name -ErrorAction Stop).Hash
    if ((Get-Content .\SHA256SUMS.txt -ErrorAction Stop) -notcontains "$sha  $name") { throw "Check failed $name" }
    Write-Output "OK $name"
}
```

아래 명령은 중간 TAR을 포함해 총 약 28 GB의 여유 공간이 필요합니다.

```powershell
New-Item -ItemType Directory -Path Dueting-High -ErrorAction Stop
cmd.exe /d /c "copy /b Dueting-High.tar.001+Dueting-High.tar.002+Dueting-High.tar.003+Dueting-High.tar.004+Dueting-High.tar.005 Dueting-High\bundle.tar"
if ($LASTEXITCODE -ne 0) { throw 'Copy failed' }
tar.exe -xf Dueting-High\bundle.tar -C Dueting-High
if ($LASTEXITCODE -ne 0) { throw 'Extraction failed' }
```

Mac으로 옮길 때는 풀린 `Models`와 `Dueting-High.sha256`, `SOURCES.txt`, `LICENSE.txt`를 함께 복사하세요. 그 폴더에서 `shasum -a 256 -c Dueting-High.sha256`으로 13개 파일을 검증합니다.

## 출처와 라이선스

- [CohereLabs / cohere-transcribe-2.0](https://huggingface.co/CohereLabs/cohere-transcribe-2.0/tree/e7a14c47621a0b2f905fe22e42f601ac0e218201)
- [Qwen / Qwen3-ASR-1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B/tree/7278e1e70fe206f11671096ffdd38061171dd6e5)

두 모델의 원본 파일은 수정하지 않았습니다. Apache-2.0 원문과 출처를 함께 제공합니다. [Dueting 카탈로그](https://github.com/coille02/Dueting/blob/v2.0.0-preview.1/native/speech/src/catalog.rs)에 고정된 파일 크기와 SHA-256을 기준으로 검증합니다.
