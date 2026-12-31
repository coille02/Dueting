import { Glossary } from './Glossary'
import { ModelManager } from './ModelManager'
import { CredentialPrompt } from './CredentialPrompt'
import { Updates } from './Updates'

// React mounts the fixed document structure once. The shared controller owns
// the updates to the transcript, history, waveform and editor DOM below.
export function App() {
  return <>
    <Workspace />
    <Settings />
    <HistoryDialogs />
    <ExportDialog />
    <MinutesDialog />
    <WikiDialog />
    <ProgressDialog />
    <CredentialPrompt />
  </>
}

function Workspace() {
  return (
    <>
    <aside>
      <div className="brand"><span className="mark"><i></i><i></i><i></i><i></i><i></i></span>Dueting</div>
      <button className="create" data-go="new"><span data-icon="plus"></span>새 기록</button>
      <div className="section-label">최근 기록</div>
      <div id="history"></div>
      <div className="links">
        <button data-go="demo"><span data-icon="book"></span>대조 예시 보기</button>
        <button data-go="reveal"><span data-icon="folder"></span>저장 폴더 열기</button>
        <button data-go="settings"><span data-icon="settings"></span>설정<span className="updateBadge">새 버전</span><span className="keyhint">⌘ ,</span></button>
      </div>
    </aside>
    <main>
      <header><span id="crumb">새 기록</span><div className="spacer"></div>
        <div className="inline dim" id="privacy"><span data-icon="lock"></span>이 Mac에 저장</div>
        <div id="docTools" hidden>
          <button className="small" data-go="openMarkdown" title="이 기록의 Markdown 폴더 열기"><span data-icon="folder"></span>Markdown</button>
          <button className="small primary" data-go="minutes"><span data-icon="book"></span>회의록</button>
          <button id="issueBtn" className="small" data-go="issue" hidden>Jira</button>
          <button title="전사문 복사" data-go="copy" className="icon"><span data-icon="copy"></span></button>
          <button data-go="export" className="small"><span data-icon="export"></span>내보내기</button>
          <button data-go="trash" title="휴지통으로 이동" className="icon danger"><span data-icon="trash"></span></button>
        </div>
      </header>
      <div id="notices" role="status" aria-live="polite"></div>
      <div id="workspace">
        <section id="home">
          <div className="welcome">
            <div id="illustration" aria-hidden="true"></div>
            <h1>회의 내용을 기록하세요</h1>
            <div className="captureOption">
              <div className="captureModes" role="radiogroup" aria-label="이번 녹음 환경">
                <label><input id="roomAudio" type="radio" name="captureMode" autoComplete="off" defaultChecked />
                  <span>회의실·대면<small>마이크만 · 현장 대화와 별도 회의실 스피커</small></span>
                </label>
                <label><input id="systemAudio" type="radio" name="captureMode" autoComplete="off" />
                  <span>이 Mac에서 Meet 재생<small>마이크와 Mac 소리 · 실험 기능</small></span>
                </label>
              </div>
              <div className="deviceInfo">
                <span>기본 마이크 <b id="defaultMic">확인 불가</b></span>
                <button className="small" data-go="inputDevice" disabled aria-label="기본 마이크 새로고침">새로고침</button>
                <span>마이크 모드는 녹음 중에 표시됩니다.</span>
              </div>
              <div id="roomHint">회의실 스피커와 먼 자리의 발언까지 담으려면 ‘표준’ 모드로 시작하세요.</div>
              <div id="meetHint" hidden>혼자 참여한다면 Mac 소리에 원격 발언이 담기는지 확인한 뒤 ‘음성 분리’를 비교해 보세요.</div>
              <div className="captureOutput">
                <label id="trackOption" hidden><input id="separateTracks" type="checkbox" autoComplete="off" /> 마이크와 Mac 소리도 각각 파일로 저장</label>
                <span id="captureFiles" role="status"></span>
              </div>
              <div className="consent">녹음 전 참석자의 동의를 확인하세요. <span id="captureNotice" hidden>다른 앱 소리도 녹음됩니다. 알림음을 꺼 주세요.</span></div>
            </div>
            <div className="actions">
              <button data-go="record" className="primary big" disabled><span className="dot"></span><span id="recordLabel">준비 중</span></button>
              <button data-go="pick" className="big"><span data-icon="file"></span>파일 가져오기</button>
            </div>
          </div>
          <div id="homeConfig"></div>
        </section>
        <section id="rec" hidden>
          <div className="record-card">
            <div className="record-label"><i className="dot"></i><span id="recTitle">마이크 준비 중</span></div>
            <div id="recTime">00:00:00</div>
            <canvas id="meter" height="240" width="1200" aria-hidden="true"></canvas>
            <div className="captureInputs" id="captureInputs">
              <div>입력 장치 <b id="recordMic">확인 불가</b> · macOS 마이크 모드 <b id="micMode">확인 중</b></div>
              <small id="isolationNotice" hidden>음성 분리로 먼 사람의 목소리가 작아질 수 있습니다. 여러 사람이 함께 있다면 ‘표준’을 권장합니다.</small>
              <div><span>마이크</span><meter id="micLevel" aria-label="마이크 입력 음량" hidden /><span>입력 대기</span></div>
              <div id="systemInput" hidden><span>Mac 소리</span><meter id="systemLevel" aria-label="Mac 소리 음량" hidden /><span>입력 대기</span></div>
            </div>
            <div className="actions">
              <button data-go="pause" className="big" id="pauseBtn">일시정지</button>
              <button data-go="finish" className="big primary"><span className="square"></span>녹음 종료</button>
            </div>
            <p id="captureHealth" role="status"></p>
          </div>
        </section>
        <section id="document" hidden>
          <div id="docHead"></div>
          <div id="player" className="player" hidden>
            <button className="round" data-go="play" id="playButton" title="재생 또는 일시정지"></button>
            <span id="now">00:00</span>
            <div className="scrub">
              <canvas id="wave"></canvas><input id="seek" type="range" min="0" max="1" step=".01" defaultValue="0" aria-label="재생 위치" />
            </div>
            <span id="duration">00:00</span>
          </div>
          <div id="docConfig"></div>
          <div id="tools"></div>
          <div id="rows"></div>
        </section>
      </div>
    </main>
    </>
  )
}

function HistoryDialogs() {
  return <>
    <dialog id="historyMenu" aria-labelledby="historyLabel">
      <div id="historyLabel"></div>
      <div role="menu" aria-labelledby="historyLabel">
        <button role="menuitem" data-go="historyRename"><span data-icon="edit"></span>회의 이름 변경</button>
        <button role="menuitem" data-go="historyReveal"><span data-icon="folder"></span>Finder에서 보기</button>
        <button role="menuitem" data-go="historyTrash" className="danger"><span data-icon="trash"></span>휴지통으로 이동</button>
      </div>
    </dialog>
    <dialog id="historyRename" aria-labelledby="historyRenameLabel">
      <div className="modalBody">
        <h2 id="historyRenameLabel">회의 이름 변경</h2>
        <input id="historyTitle" aria-label="회의 이름" maxLength={150} required />
      </div>
      <div className="footer">
        <button data-go="close">취소</button>
        <button className="primary" data-go="historySave">저장</button>
      </div>
    </dialog>
  </>
}

function Settings() {
  return (
    <dialog id="prefs" aria-label="설정">
     <div className="modalTitle"><h2>설정</h2><button data-go="close" className="icon" title="닫기"><span data-icon="x"></span></button></div>
     <div className="modalBody">
      <h3><span data-icon="cpu"></span>이 Mac에서 전사</h3>
      <div id="modelConfig"></div>
      <div className="settingRow"><div className="path"><b>모델 폴더</b><small id="models"></small></div>
       <button className="small" data-go="chooseModels">선택</button><button className="small" data-go="defaultModels">기본값</button></div>
      <div className="settingRow"><div><b>회의 언어</b><small>영어 발언이 길면 자동 감지와 정밀 대조를 권장합니다.</small></div>
        <select aria-label="회의 언어" id="language"><option value="ko">한국어</option><option value="auto">자동 감지</option><option value="en">영어</option></select>
      </div>
      <Glossary />
      <hr />
      <h3><span data-icon="spark"></span>사내 LLM 대조</h3>
      <p>대조 요청 시 검토할 두 원문과 아래 참고 용어를 보냅니다. 회의록 작성 시 선택 전사문에 포함된 교정 용어도 전송됩니다. 녹음은 보내지 않습니다.</p>
      <div className="group">
        <label htmlFor="glossary">AI 대조용 참고 용어 · 서버별 저장</label>
        <textarea id="glossary" maxLength={2000} rows={2} spellCheck={false} autoComplete="off"
          placeholder="예) Ceph, RADOS Gateway, OpenSearch, Kubernetes"></textarea>
        <small>여기에 입력한 내용은 대조할 때 매번 전부 전송합니다. 쉼표나 줄바꿈으로 구분하세요. 최대 2,000자입니다.</small>
      </div>
      <div className="group"><label htmlFor="baseURL">사내 API 기본 URL</label>
      <input className="endpoint" id="baseURL" type="url" autoComplete="off" placeholder="https://ai.example.com/v1" maxLength={2048} spellCheck="false" />
      <small>예를 들어 주소가 /v1로 끝나면 /v1/models에서 모델을 조회하고 /v1/chat/completions로 요청합니다. API 키는 아래에서 따로 등록하세요.</small></div>
      <ModelManager />
      <div className="settingRow"><div><b>API 키</b><small id="keyState"></small></div>
        <button className="small" data-go="key" id="keyBtn">키 등록</button><button className="small" data-go="forget" id="forgetBtn">삭제</button><button className="small" data-go="ping" id="pingBtn">연결 테스트</button>
      </div>
      <div className="settingRow"><div className="path"><b>추가 CA 인증서</b><small id="caFile"></small></div>
       <button className="small" data-go="chooseCA">PEM 선택</button><button className="small" data-go="clearCA">해제</button></div>
      <small>연결 테스트는 회의 내용 없이 테스트 문장만 전송합니다. 변경한 설정은 이 Mac에 저장됩니다.</small>
      <hr />
      <section id="jiraPanel">
        <div className="settingRow">
          <h3><span data-icon="export"></span>Jira 연동</h3>
          <select id="jiraMode" aria-label="등록 경로"><option value="off">끔 · 로컬 저장</option><option value="direct">Jira 직접 연결</option><option value="n8n">n8n 워크플로우</option></select>
        </div>
        <small>전사문은 이 Mac에 Markdown으로 저장됩니다. 연동을 켜도 등록 버튼을 누르기 전까지는 게시하지 않습니다.</small>
        <div id="jiraFields" hidden>
          <label>Jira 기본 주소<input id="jiraURL" type="url" placeholder="https://jira.example.com" autoComplete="off" spellCheck="false" maxLength={2048} /></label>
          <div className="inputPair">
            <label>프로젝트 키<input id="projectKey" placeholder="예) OPS" maxLength={255} spellCheck="false" /></label>
            <label>이슈 유형 이름 또는 ID<input id="issueType" placeholder="예) Task 또는 10001" maxLength={255} /></label>
          </div>
          <div id="relayFields" hidden>
            <label>n8n 기본 주소<input id="n8nURL" type="url" placeholder="https://flow.example.com" autoComplete="off" spellCheck="false" maxLength={2048} /></label>
            <label>기존 Jira 인증 정보 ID <span className="dim">선택</span><input id="jiraCredentialId" placeholder="n8n HTTP Header Auth의 ID" maxLength={64} spellCheck="false" /></label>
            <small>비워 두면 워크플로우 생성 시 Jira 토큰을 n8n 인증 정보로 등록합니다. n8n API 키는 그때 한 번만 입력합니다.</small>
          </div>
          <label className="toggleLine"><input id="quickPost" type="checkbox" />미리보기 없이 바로 등록하는 버튼 표시</label>
        </div>
        <div className="settingRow" id="jiraApplyRow" hidden><small>변경한 연결 설정을 먼저 저장하세요.</small><button className="small primary" data-go="jiraSettings">연동 설정 저장</button></div>
        <div id="jiraAuth" hidden>
          <div className="settingRow" id="patRow"><div><b>Jira 개인 액세스 토큰</b><small id="patState"></small></div>
            <button id="patButton" className="small" data-go="jiraToken">토큰 등록</button><button className="small" data-go="jiraForget">삭제</button></div>
          <div className="settingRow"><div className="path"><b>연동용 CA 인증서</b><small id="jiraCAFile"></small></div>
            <button className="small" data-go="jiraCA">PEM 선택</button><button className="small" data-go="jiraClearCA">해제</button></div>
          <div className="settingRow" id="relaySetup" hidden><div><b>전용 워크플로우</b><small id="relayState"></small></div>
            <button className="small" data-go="n8nSetup">워크플로우 생성</button>
            <button className="small" data-go="n8nForget">연결 해제</button></div>
          <div className="settingRow"><small>프로젝트와 유형만 조회합니다. 생성 권한과 필수 필드는 별도입니다.</small>
            <button className="small primary" data-go="jiraCheck">연결 확인</button></div>
        </div>
      </section>
      <hr />
      <Updates />
     </div>
     <div className="footer">
       <span>Dueting 2.0.0 · 빌드 15</span>
       <button className="updateLink" onClick={() => document.getElementById('updates')?.focus()}>앱 업데이트</button>
       <button className="primary" data-go="prefsDone">완료</button>
     </div>
    </dialog>
  )
}

function ExportDialog() {
  return (
    <dialog id="exportDialog" aria-label="전사문 내보내기">
     <div className="modalTitle"><h2>전사문 내보내기</h2><button data-go="close" className="icon" title="닫기"><span data-icon="x"></span></button></div>
     <div className="modalBody">
      <p id="unconfirmed"></p>
      <button className="format" data-export="txt"><b>TXT</b>선택된 전사문만</button>
      <button className="format" data-export="md"><b>Markdown</b>시간과 재확인 표시 포함</button>
      <button className="format" data-export="srt"><b>SRT</b>음성 구간별 자막</button>
      <button className="format" data-export="json"><b>JSON</b>인식 원문과 수정 결과, 구간 정보 포함</button>
     </div>
    </dialog>
  )
}

function MinutesDialog() {
  return (
    <dialog id="minutesDialog" aria-labelledby="documentHeading">
     <div className="modalTitle">
       <h2 id="documentHeading">회의록</h2>
       <select id="sourceKind" aria-label="문서 선택">
        <option value="minutes">회의록</option><option value="final">선택 전사문</option>
        <option value="a">A 전사 원문</option><option value="b">B 전사 원문</option>
       </select>
       <span className="spacer"></span>
       <button className="small" id="lastIssue" data-go="openIssue" hidden></button>
       <button data-go="leaveMinutes" className="icon" title="닫기"><span data-icon="x"></span></button>
     </div>
     <div className="modalBody">
      <div id="draftControls">
        <div className="inline">
         <button className="small" data-go="minutesDraft"><span data-icon="spark"></span>전사문으로 초안 작성</button>
         <span id="usedModel" className="dim"></span><span className="spacer"></span>
         <button className="small" data-go="previousDraft" hidden>이전 내용 복원</button>
        </div>
        <div className="inline instructionRow">
         <input id="instruction" maxLength={2000} placeholder="예) 결정 사항과 담당자별 후속 작업을 짧게 정리해 줘" aria-label="사내 AI 요청 사항" />
         <button className="small" data-go="maskText" data-target="instruction">요청 가리기</button>
         <button className="small" data-go="minutesRevise">사내 AI로 수정</button>
        </div>
        <details id="draftStats" hidden><summary></summary><div></div></details>
        <small id="draftHint">후속 작업은 한 줄에 ‘- 작업 | 담당자 | 기한’으로 적으면 Jira 표로 변환됩니다.</small>
      </div>
      <div id="sourceHint" hidden></div>
      <div className="editorGrid">
       <div id="priorColumn" hidden><label htmlFor="previousText">AI 적용 전</label><textarea readOnly id="previousText"></textarea></div>
       <div><label htmlFor="documentText" id="editorTitle">로컬 Markdown</label>
        <textarea id="documentText" spellCheck="false" maxLength={200000}></textarea></div>
      </div>
      <div id="minutesReview" hidden></div>
      <div className="inline"><small id="saveState" role="status"></small><span className="spacer"></span><small id="docDestination"></small></div>
     </div>
     <div className="footer" id="docFooter">
       <button className="small" data-go="maskText" data-target="documentText">민감정보 가리기</button>
       <button data-go="saveMinutes">Markdown 저장</button>
       <span className="spacer"></span><button data-go="leaveMinutes">닫기</button>
       <button data-go="previewWiki" className="primary">Jira 미리보기</button>
       <button data-go="quickPublish" hidden>바로 등록</button>
     </div>
     <div className="footer" id="discardNotes" hidden>
       <span>저장하지 않은 수정 내용을 버릴까요?</span><span className="spacer"></span>
       <button data-go="keepEditing">계속 편집</button><button className="danger" data-go="discardMinutes">저장 안 함</button>
     </div>
    </dialog>
  )
}

function WikiDialog() {
  return (
    <dialog id="wikiDialog" aria-labelledby="jiraHeading">
     <div className="modalTitle"><h2 id="jiraHeading">Jira 미리보기</h2><button className="icon" data-go="backEditor" title="편집기로 돌아가기"><span data-icon="x"></span></button></div>
     <div className="modalBody">
      <div id="issueDestination"></div>
      <label htmlFor="issueSummary">이슈 제목</label>
      <div className="inline"><input id="issueSummary" maxLength={255} />
       <button className="small" data-go="maskText" data-target="issueSummary">제목 가리기</button></div>
      <div className="inline">
       <button className="pill on" id="wikiEdit" aria-pressed="true">마크업 수정</button>
       <button className="pill" id="wikiRead" aria-pressed="false">서식 보기</button>
       <span className="spacer"></span><button className="small" data-go="maskText" data-target="issueBody">민감정보 가리기</button><small id="wikiCount"></small>
      </div>
      <textarea id="issueBody" aria-label="Jira 마크업" spellCheck="false"></textarea>
      <article id="wikiPaper" aria-label="Jira 서식 예시" tabIndex={0} hidden></article>
      <small>게시용 수정은 로컬 회의록에 반영되지 않습니다. 서식은 Jira 설정에 따라 달라질 수 있습니다.</small>
      <small id="issueHelp"></small>
     </div>
     <div className="footer">
       <button data-go="backEditor">편집기로</button>
       <span className="spacer"></span>
       <button data-go="wikiCopy">마크업 복사</button>
       <button data-go="publish" className="primary">이슈 등록</button>
     </div>
    </dialog>
  )
}

function ProgressDialog() {
  return (
    <dialog id="busyDialog" aria-labelledby="stage">
     <div className="modalBody">
      <h2 id="stage">준비 중</h2>
      <progress id="progress" value={0} max="1"></progress>
      <div className="settingRow"><span id="detail"></span><button className="small" data-go="cancel">중단</button></div>
     </div>
    </dialog>
  )
}
