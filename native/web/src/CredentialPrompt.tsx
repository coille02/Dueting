import { useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { settings, submitCredential } from './bridge'
import { type CredentialRequest, validSecret } from './settings'

export function CredentialPrompt() {
  const { request } = useSyncExternalStore(settings.subscribe, settings.snapshot)
  return request && <Prompt request={request} />
}

function Prompt({ request }: { request: CredentialRequest }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const input = useRef<HTMLInputElement>(null)
  const [invalid, setInvalid] = useState(false)
  const setup = request.action === 'n8nSetup'
  const label = setup ? 'n8n API 키' : request.action === 'jiraToken' ? 'Jira 개인 액세스 토큰' : '사내 API 키'

  useLayoutEffect(() => {
    const field = input.current!
    const modal = dialog.current!
    modal.showModal()
    field.focus()
    return () => {
      field.value = ''
      modal.close()
    }
  }, [])

  function confirm() {
    const field = input.current
    if (!field) return
    const value = field.value.trim()
    if (!validSecret(request.action, value)) {
      setInvalid(true)
      field.select()
      return
    }
    field.value = ''
    submitCredential(request, value)
  }

  return (
    <dialog id="credentialDialog" ref={dialog} aria-labelledby="credentialTitle"
            onCancel={e => { e.preventDefault(); settings.dismiss() }}>
      <div className="modalTitle">
        <h2 id="credentialTitle">{setup ? 'n8n 워크플로우 생성' : label + ' 저장'}</h2>
      </div>
      <div className="modalBody">
        <div id="credentialDestination" dir="ltr">{request.destination}</div>
        {setup ? <>
          {request.jiraCredentialId
            ? <p>n8n에 등록된 HTTP Header Auth 인증 정보 <b>{request.jiraCredentialId}</b>을 사용합니다.</p>
            : <p className="sensitive"><b>등록한 Jira 토큰을 위 n8n 서버로 보내 별도 인증 정보로 저장합니다.</b> 승인된 서버인지 확인하세요.</p>}
          <p>웹훅 인증 정보와 이슈 생성 워크플로우를 만들고 활성화합니다.
            회의 내용은 보내지 않습니다. n8n API 키는 이번 설정에만 사용합니다.</p>
        </> : <p>이 주소에 사용할 인증 값을 macOS 키체인에 저장합니다. Bearer 접두사는 제외하세요.</p>}
        <label htmlFor="credential">{label}</label>
        <input id="credential" ref={input} type="password" autoComplete="off" spellCheck={false}
               autoCapitalize="none" autoCorrect="off" aria-invalid={invalid}
               onInput={() => setInvalid(false)}
               onKeyDown={e => {
                 if (e.key === 'Enter' && !e.nativeEvent.isComposing && !e.repeat) {
                   e.preventDefault()
                   confirm()
                 }
               }} />
        {invalid && <small role="alert">공백 없이 인증 값만 {setup ? '16,384' : '4,096'}자 이내로 입력하세요.</small>}
      </div>
      <div className="footer">
        <span className="spacer" />
        <button type="button" onClick={settings.dismiss}>취소</button>
        <button type="button" className="primary" onClick={confirm}>{setup ? '생성 및 활성화' : '저장'}</button>
      </div>
    </dialog>
  )
}
