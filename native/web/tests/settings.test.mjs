import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Settings, credentialRequest, defaults, models, validSecret } from '../src/settings.ts'

const endpoint = 'https://ai.example.test'
const jira = {
  mode: 'n8n',
  baseURL: 'https://tracker.example.test',
  n8nURL: 'https://relay.example.test',
  project: 'OPS',
  issueType: 'Task',
  target: 'https://tracker.example.test · OPS · Task\n경유 서버 https://relay.example.test',
  hasToken: true,
}

test('DeepSeek 1214 is the default and respects a saved selection or an empty list', () => {
  const settings = new Settings()
  const id = 'DeepSeek-V4.1-Flash-1214'
  assert.equal(settings.snapshot().selected, id)
  assert.deepEqual(defaults, [
    id, 'DeepSeek-V4.1-Flash-NVFP4', 'GLM-5.3-NVFP4', 'GLM-5.3-Flash-NVFP4',
  ])
  settings.render({ model: '' }, '')
  assert.equal(settings.snapshot().selected, id)
  for (const model of defaults) {
    settings.render({ model }, '')
    assert.deepEqual(settings.snapshot().active, defaults)
    assert.equal(settings.snapshot().selected, model)
  }
  settings.render({ model: '', modelIDs: '' }, '')
  assert.deepEqual(settings.snapshot().active, [])
  assert.equal(settings.snapshot().selected, '')
})

test('server model candidates are filtered, de-duplicated and scoped to the authenticated endpoint', () => {
  const settings = new Settings()
  const custom = 'vendor/voice.2:fp8+q@local'
  const options = { baseURL: endpoint, model: custom, modelIDs: 'a\r\n' + custom }
  settings.render(options, '')
  settings.fetched(['x'])
  assert.equal(settings.snapshot().candidates, null)
  settings.render(options, '키체인')
  settings.fetched([null, custom, 'invalid id', 'dup', 'dup', '<script>', 'x'.repeat(201)])
  assert.deepEqual(settings.snapshot().candidates, [custom, 'dup'])
  assert.deepEqual(settings.snapshot().active, ['a', custom])
  assert.equal(models(Array.from({ length: 501 }, (_, i) => 'model' + i)).length, 500)
  settings.render({ ...options, baseURL: 'https://other.example.test' }, '키체인')
  assert.equal(settings.snapshot().candidates, null)
})

test('secret validation enforces limits, excludes whitespace and rejects header prefixes', () => {
  for (const action of ['key', 'jiraToken', 'n8nSetup']) {
    const size = action === 'n8nSetup' ? 16384 : 4096
    assert.ok(validSecret(action, 'X'.repeat(size)))
    assert.ok(!validSecret(action, 'X'.repeat(size + 1)))
    for (const invalid of ['', 'Bearer value', 'a\nb', 'a\0b', '공백']) {
      assert.ok(!validSecret(action, invalid))
    }
  }
})

test('credentials are bound to their own destination and setup uses only an authorized route', () => {
  assert.equal(credentialRequest('key', '', jira), null)
  assert.equal(credentialRequest('key', endpoint, jira).destination, endpoint)
  assert.equal(credentialRequest('jiraToken', endpoint, jira).destination, jira.baseURL)
  assert.equal(credentialRequest('n8nSetup', endpoint, jira).destination, jira.target)
  for (const changes of [{ hasToken: false }, { workflowId: '72' }, { mode: 'off' }, { mode: 'direct' }]) {
    assert.equal(credentialRequest('n8nSetup', endpoint, { ...jira, ...changes }), null)
  }
  const settings = new Settings()
  settings.receive({ type: 'prefs', jira })
  assert.ok(settings.open('n8nSetup'))
  const request = settings.snapshot().request
  assert.ok(settings.matches(request))
  settings.receive({ type: 'prefs', jira: { ...jira, jiraCredentialId: 'different' } })
  assert.ok(!settings.matches(request))
  settings.dismiss()
  settings.receive({ type: 'busy', job: 'review' })
  assert.ok(!settings.open('jiraToken'))
  settings.receive({ type: 'busy', job: '' })
  assert.ok(settings.open('jiraToken'))
  assert.ok(!settings.matches(request))
})
