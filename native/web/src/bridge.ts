import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { mount } from 'virtual:dueting-controller'
import { Settings, type Command, type CredentialRequest } from './settings'

type NativeEvent = Parameters<Settings['receive']>[0] & Record<string, unknown>
declare global {
  interface Window { receive(event: NativeEvent): void }
}

export const settings = new Settings()

const qualities = {
  high: ['정확도 우선', 'Cohere Transcribe 2', 'Qwen3-ASR 1.7B', '9.00'],
  standard: ['균형', 'Cohere Transcribe 2', 'Qwen3-ASR 0.6B', '6.18'],
  light: ['경량', 'Transcribe 2 Nano', 'Qwen3-ASR 0.6B', '2.80'],
}

function warn(message: string) {
  window.receive({ type: 'warning', message })
}

function dispatch(message: Command) {
  // The native app emits safe, localized errors via the event stream.
  // Never echo raw IPC rejection strings, which can contain request data.
  void invoke('dispatch', { message }).catch(() =>
    warn('앱과 통신할 수 없습니다. 작업 결과를 확인해 주세요.'))
}

export function submitCredential(request: CredentialRequest, secret: string) {
  const valid = settings.matches(request)
  settings.dismiss()
  if (!valid) {
    warn('연결 설정이 바뀌었습니다. 주소와 인증 정보를 확인한 뒤 다시 시도하세요.')
    return
  }
  dispatch({ ...request, value: '', secret })
}

export function postMessage(message: Command) {
  const { action } = message
  if (action === 'key' || action === 'jiraToken' || action === 'n8nSetup') {
    if (!settings.open(action)) warn('먼저 연결 주소와 인증 설정을 확인해 주세요.')
    return
  }
  dispatch(message)
}

export async function start() {
  // Subscribe before the controller dispatches boot. Cold starts may emit
  // prefs and state before the command promise has settled.
  await listen<NativeEvent>('dueting', ({ payload }) => {
    settings.receive(payload)
    window.receive(payload)
  })
  mount({ postMessage }, qualities, settings)
}
