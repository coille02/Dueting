// Menu label, actual recognizer A/B, combined download size in GB, mode hint.
type Profile = [label: string, a: string, b: string, size: string, hint: string]
const full = 'Cohere Transcribe 2.0'
const large = 'Qwen3-ASR 1.7B'
const koasr = 'KoASR Nano 450M'

export const qualities: Record<string, Profile> = {
  koasr: ['빠른 전사', koasr, '', '0.94', 'KoASR 단독'],
  koasr_balanced: ['균형', koasr, large, '5.65', '필요한 구간만 Qwen 대조'],
  koasr_high: ['정밀 대조', koasr, large, '5.65', '전체 구간 Qwen 대조'],
  qwen: ['Qwen 단독', large, '', '4.70', '기술 회의 초안'],
}

// Historical labels are display-only. They cannot be selected or prepared.
export const archived: Record<string, Profile> = {
  fast: ['Cohere 단독', full, '', '4.30', '기존 빠른 전사'],
  balanced: ['Cohere 균형', full, large, '9.00', '필요한 구간만 Qwen 대조'],
  high: ['Cohere 전체 대조', full, large, '9.00', '전체 구간 Qwen 대조'],
  koasr_dual: ['Cohere + KoASR', full, koasr, '5.24', '전체 구간 KoASR 대조'],
  standard: ['기존 균형', full, 'Qwen3-ASR 0.6B', '6.18', '모든 구간 대조'],
  light: ['기존 경량', 'Cohere Transcribe 2.0 Nano', 'Qwen3-ASR 0.6B', '2.80', '모든 구간 대조'],
}
