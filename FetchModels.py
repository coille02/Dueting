"""인터넷 사용이 가능한 환경에서 모델을 준비한 후 맥으로 옮길 때 사용합니다."""
from argparse import ArgumentParser
import hashlib
import os
from pathlib import Path
from engine import asr

SHA256 = {
    'cohere-transcribe-2.0-8bit': 'e9b0b6e871d69f3a79567a335775d1db33cf88c5cfec6f90f2f0f2bdb43f8571',
    'cohere-transcribe-2.0-nano-8bit': 'f2f6c7d47702ff49b4b17d94f1876d92e136d6abfd74cc2364ddf0769764790f',
    'Qwen3-ASR-1.7B-8bit': 'bf304b009cc7eca79283056f787b44c952d24ac22cec787b39732bba3c23c13c',
    'Qwen3-ASR-0.6B-8bit': 'b5bfe4abc1b4c6e58b633096682ec2b6297298add1527119936107d211adf0e8',
}

def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument('--quality', choices=['high','standard','light'], default='high')
    parser.add_argument('--dest', type=Path, default=Path(__file__).resolve().parent / 'Models')
    parser.add_argument('--verify', action='store_true', help='다운로드 없이 기존 파일 검사')
    args = parser.parse_args()
    opts = dict(quality=args.quality, models=str(args.dest.expanduser().resolve()))
    os.environ.pop('DUETING_API_KEY', None)
    os.environ['HF_HUB_DISABLE_IMPLICIT_TOKEN'] = '1'
    if not args.verify and not all(asr.status(opts).values()):
        try:
            import huggingface_hub
        except ImportError:
            raise SystemExit('먼저 python3 -m pip install huggingface-hub==2.7.0 socksio==1.0.0 을 실행하세요.')
        try:
            asr.prepare(opts, lambda e:print(e.get('stage',''), flush=True))
        except asr.AsrError as exc:
            raise SystemExit(str(exc)) from None
    ready = asr.status(opts)
    for slot, model in asr._models(opts).items():
        if not ready[slot]:
            raise SystemExit(model.name + ' 모델의 구성을 확인하세요.')
        print(model.name + ' 가중치 검사 중', flush=True)
        with (asr._folder(opts,model) / 'model.safetensors').open('rb') as f:
            digest = hashlib.file_digest(f, 'sha256').hexdigest()
        if digest != SHA256[model.name]:
            raise SystemExit(model.name + ' 가중치의 SHA-256이 다릅니다. 파일을 확인하세요.')
    print('가중치 검사 완료 ·', opts['models'])

if __name__ == '__main__':
    main()
