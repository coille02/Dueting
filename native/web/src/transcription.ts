// Shared controller fields: menu label, recognizer A, recognizer B, total GB, mode hint.
type Profile = [label: string, a: string, b: string, size: string, hint: string]
const full = 'Cohere Transcribe 2.0'
const large = 'Qwen3-ASR 1.7B'
const koasr = 'KoASR Nano 450M'

export const qualities: Record<string, Profile> = {
  fast: ['빠른 전사', full, '', '4.30', 'Cohere 단독'],
  balanced: ['균형', full, large, '9.00', '필요한 구간만 대조'],
  high: ['정확도 우선', full, large, '9.00', '모든 구간 대조'],
  qwen: ['Qwen 단독', large, '', '4.70', '기술 회의 초안'],
  koasr: ['KoASR Nano', koasr, '', '0.94', '한국어 중심 경량 전사'],
  koasr_dual: ['KoASR 대조', full, koasr, '5.24', 'Cohere와 모든 구간 대조'],
  // Existing recordings keep their actual engine names. Old installations can
  // continue using their downloaded weights without silently switching models.
  standard: ['기존 균형', full, 'Qwen3-ASR 0.6B', '6.18', '모든 구간 대조'],
  light: ['기존 경량', 'Cohere Transcribe 2.0 Nano', 'Qwen3-ASR 0.6B', '2.80', '모든 구간 대조'],
}
