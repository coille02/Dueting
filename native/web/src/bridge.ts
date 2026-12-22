import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { mount } from 'virtual:dueting-controller'
import { Settings, type Command, type CredentialRequest } from './settings'
import { qualities, archived } from './transcription'

type NativeEvent = Parameters<Settings['receive']>[0] & Record<string, unknown>
declare global {
  interface Window { receive(event: NativeEvent): void }
}

export const settings = new Settings()

type GlossaryListener = (event: NativeEvent) => void
let glossaryListener: GlossaryListener | undefined

export function watchGlossary(fn: GlossaryListener) {
  glossaryListener = fn
  return () => { glossaryListener = undefined }
}

function warn(message: string) {
  window.receive({ type: 'warning', message })
}

function dispatch(message: Command) {
  // The native app emits safe, localized errors via the event stream.
  // Never echo raw IPC rejection strings, which can contain request data.
  void invoke('dispatch', { message }).catch(() => {
    if (message.action === 'minutesDraft' || message.action === 'minutesRevise') {
      window.receive({ type: 'minutesError', id: message.id, message: '앱과 통신할 수 없습니다. 기존 내용을 유지했습니다. 다시 시도하세요.' })
      return
    }
    if (message.action === 'saveGlossary') glossaryListener?.({ type: 'error' })
    warn('앱과 통신할 수 없습니다. 작업 결과를 확인해 주세요.')
  })
}

export function submitCredential(request: CredentialRequest, secret: string) {
  const valid = settings.matches(request)
  settings.dismiss()
  if (!valid) {
    warn('연결 설정이 바뀌었습니다. 주소와 인증 정보를 확인한 뒤 다시 시도하세요.')
    return
  }
  if (request.action === 'key') settings.clearCandidates()
  dispatch({ ...request, value: '', secret })
}

export function postMessage(message: Command) {
  const { action } = message
  if (action === 'key' || action === 'jiraToken' || action === 'n8nSetup') {
    if (!settings.open(action)) warn('먼저 연결 주소와 인증 설정을 확인해 주세요.')
    return
  }
  if (action === 'forget' || action === 'modelsFetch') settings.clearCandidates()
  dispatch(message)
}

export async function start() {
  // Subscribe before the controller dispatches boot. Cold starts may emit
  // prefs and state before the command promise has settled.
  await listen<NativeEvent>('dueting', ({ payload }) => {
    settings.receive(payload)
    glossaryListener?.(payload)
    window.receive(payload)
  })
  mount({ postMessage }, qualities, settings, archived)
}
