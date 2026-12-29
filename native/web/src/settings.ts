export type Command = { action: string; [key: string]: unknown }
export type Options = { baseURL?: string; caFile?: string; model: string; modelIDs?: string; minutesFallback?: boolean }
export type JiraSettings = {
  mode?: 'off' | 'direct' | 'n8n'
  baseURL?: string
  n8nURL?: string
  project?: string
  issueType?: string
  jiraCredentialId?: string
  hasToken?: boolean
  workflowId?: string
  target?: string
}
export type CredentialAction = 'key' | 'jiraToken' | 'n8nSetup'
export type CredentialRequest = {
  action: CredentialAction
  destination: string
  jiraCredentialId?: string
}

export const defaults = [
  'DeepSeek-V4.1-Flash-1214', 'DeepSeek-V4.1-Flash-NVFP4', 'GLM-5.3-NVFP4', 'GLM-5.3-Flash-NVFP4',
]
export const limit = 500
export const validModel = (id: unknown): id is string =>
  typeof id === 'string' && /^[A-Za-z0-9][A-Za-z0-9._:/+@-]{0,199}$/.test(id)

export function models(ids: unknown[]): string[] {
  return [...new Set(ids.filter(validModel))].slice(0, limit)
}

export function searchModels(ids: string[], query: string): string[] {
  const term = query.trim().toLowerCase()
  return term ? ids.filter(id => id.toLowerCase().includes(term)) : ids
}

// The discovery API supplies names, not a capabilities manifest.
export function modelHint(id: string) {
  const parts = id.toLowerCase().split(/[^a-z0-9]+/)
  if (parts.includes('ocr')) return 'OCR'
  if (parts.includes('embedding') || parts.includes('embeddings')) return '임베딩'
  return ''
}

export function validSecret(action: CredentialAction, secret: string) {
  return secret.length <= (action === 'n8nSetup' ? 16384 : 4096) && /^[!-~]+$/.test(secret)
}

export function credentialRequest(
  action: CredentialAction,
  endpoint: string,
  jira: JiraSettings,
): CredentialRequest | null {
  if (action === 'key') return endpoint ? { action, destination: endpoint } : null
  if (!jira.baseURL || !jira.mode || jira.mode === 'off') return null
  if (action === 'jiraToken') return { action, destination: jira.baseURL }
  if (jira.mode !== 'n8n' || !jira.n8nURL || !jira.project || !jira.issueType ||
      !jira.target || jira.workflowId || !(jira.hasToken || jira.jiraCredentialId)) return null
  return { action, destination: jira.target, jiraCredentialId: jira.jiraCredentialId || '' }
}

type View = {
  active: string[]
  selected: string
  minutesFallback: boolean
  candidates: string[] | null
  canQuery: boolean
  busy: boolean
  request: CredentialRequest | null
}

// Keep model IDs and destinations in memory only. Secrets never enter this
// store, React state, browser storage or a replayable command history.
export class Settings {
  private endpoint = ''
  private keySource = ''
  private caFile = ''
  private listing = false
  private jira: JiraSettings = {}
  private listeners = new Set<() => void>()
  private view: View = {
    active: defaults, selected: defaults[0], candidates: null, minutesFallback: false,
    canQuery: false, busy: false, request: null,
  }

  subscribe = (callback: () => void) => {
    this.listeners.add(callback)
    return () => { this.listeners.delete(callback) }
  }

  snapshot = () => this.view

  private update(change: Partial<View>) {
    this.view = { ...this.view, ...change }
    this.listeners.forEach(listener => listener())
  }

  receive(event: { type: string; jira?: JiraSettings; job?: string }) {
    if (event.type === 'prefs') this.jira = event.jira || {}
    if (event.type === 'busy') {
      this.listing = event.job === 'modelsFetch' && this.view.canQuery
      this.update({ busy: Boolean(event.job), candidates: this.listing ? null : this.view.candidates })
    }
  }

  render = (opts: Options, keySource: string) => {
    const endpoint = opts.baseURL || ''
    const caFile = opts.caFile || ''
    const canQuery = Boolean(endpoint && keySource)
    const sameServer = canQuery && this.endpoint === endpoint &&
      this.keySource === keySource && this.caFile === caFile
    if (!sameServer) this.listing = false
    const active = opts.modelIDs === undefined ? defaults : models(opts.modelIDs.split(/\r?\n/))
    const selected = active.includes(opts.model) ? opts.model : (active[0] || '')
    this.endpoint = endpoint
    this.keySource = keySource
    this.caFile = caFile
    this.update({ active, selected, minutesFallback: opts.minutesFallback === true,
                  candidates: sameServer ? this.view.candidates : null, canQuery })
  }

  clearCandidates() {
    this.listing = false
    this.update({ candidates: null })
  }

  fetched = (ids: unknown[]) => {
    if (!this.listing) return
    this.listing = false
    this.update({ candidates: models(Array.isArray(ids) ? ids : []) })
  }

  chooseCandidate(id: string): Command | null {
    const { active, selected, candidates, busy } = this.view
    if (busy || selected === id || !candidates?.includes(id)) return null
    if (active.includes(id)) return { action: 'opt', key: 'model', value: id }
    return active.length < limit ? { action: 'modelAdd', value: id } : null
  }

  open(action: CredentialAction): boolean {
    if (this.view.busy || this.view.request) return false
    const request = credentialRequest(action, this.endpoint, this.jira)
    if (!request) return false
    this.update({ request })
    return true
  }

  // Invalidate an in-progress prompt if a different server, route or credential
  // was saved while it was displayed.
  matches(request: CredentialRequest) {
    const current = credentialRequest(request.action, this.endpoint, this.jira)
    return !this.view.busy && request === this.view.request &&
      current?.destination === request.destination &&
      current.jiraCredentialId === request.jiraCredentialId
  }

  dismiss = () => this.update({ request: null })
}
