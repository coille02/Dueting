"""Exercise draft review, evidence playback and Jira preview in the offline bundle."""
import os
import re

from smoke import mount, sync_playwright
from evidence_check import check_summary_links


def check_task_clicks(page):
    def emit(kind, **kw):
        page.evaluate("event => window.emit(event)", dict(type=kind, **kw))

    def go(action):
        page.locator(f"[data-go={action}]").first.click()

    def commands():
        return page.evaluate("commands.splice(0)")

    errors = mount(page)
    assert commands() == [dict(action="boot")]
    opts = dict(quality="koasr", language="ko", model="mock", modelIDs="mock",
                glossary="", baseURL="https://ai.example.test/v1")
    emit("prefs", opts=opts, keySource="키체인", ready=dict(a=True, b=False), jira=dict(mode="off"))
    labels = ["접근권한 확인", "일정 조율", "배포 계획 다시 확인"]
    rows = [dict(id=i, start=i*10, end=i*10+5, a=label, b="", text=label+" 부탁드립니다.",
                 status="check" if i == 2 else "solo") for i, label in enumerate(labels)]
    rows[0]["text"] += " 현재 권한과 신청 내역을 먼저 확인해 주세요." * 24
    doc = dict(id="multi", title="운영 회의", state="done", created=1700000000, duration=25,
               quality="koasr", language="ko", rows=rows, peaks=[0.1, 0.5])
    emit("state", session=doc, history=[doc], sourceVersion="a")
    go("minutes")
    go("minutesDraft")
    assert commands()[0]["action"] == "minutesDraft"
    tags = ["근거 00:00:00", "근거 00:00:10", "원문 대조 필요"]
    tasks = [f"{label} 〔{tag}〕 | 미기재 | 미기재" for label, tag in zip(labels, tags)]
    emit("draft", id=doc["id"], sourceVersion="a", minutes="## 논의 내용\n- 권한 검토 〔근거 00:00:00〕\n\n## 후속 작업\n",
         minutesReview=dict(tasks=tasks, items=[]))
    queue = page.locator("#minutesReview")
    accept = queue.locator("[data-review=accept]")
    queue.evaluate("el => el.scrollIntoView({block:'center'})")
    x, y, hit = accept.first.evaluate("""b => {
        const r = b.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2;
        return [x, y, document.elementFromPoint(x,y) === b];
    }""")
    assert hit, "Mouse cannot reach the task action above a long source excerpt"
    page.mouse.dblclick(x, y, delay=60)
    assert page.input_value("#documentText").count(tasks[0]) == 1
    go("previewWiki")
    wiki = page.input_value("#issueBody")
    assert commands() == []
    assert accept.count() == 2 and wiki.count(labels[0]) == 1 and labels[1] not in wiki, wiki
    go("backEditor")
    queue.locator("[data-review=dismiss]").first.click()

    def play_candidate(container):
        item = container.locator(".reviewRow").filter(has_text=labels[2])
        button = item.locator("[data-evidence]")
        assert button.count() == 1 and "후보" in button.inner_text(), item.inner_text()
        button.click()
        assert commands() == [dict(action="play", start=20, end=25)]

    play_candidate(queue)
    accept.first.press("Enter")
    evidence = page.locator("#sourceHint")
    evidence.locator("summary").click()
    play_candidate(evidence)
    go("saveMinutes")
    saved, = commands()
    assert "minutesReview" not in saved and tasks[2] in saved["value"]
    emit("minutesSaved", id=doc["id"], minutes=saved["value"], sourceVersion="b", minutesStale=False)
    go("leaveMinutes")
    go("minutes")
    evidence.locator("summary").click()
    play_candidate(evidence)
    assert not errors, errors


def check_review_position(page):
    errors = mount(page)

    def emit(kind, **kw):
        page.evaluate("event => window.emit(event)", dict(type=kind, **kw))

    rows = [dict(id=i, start=i*10, end=i*10+5, a="검증", b="", text=f"검증 작업 {i}번 요청", status="solo")
            for i in range(68)]
    tasks = [f"검증 작업 {i}번 요청 〔근거 00:00:{i*10:02}〕 | 미기재 | 미기재" for i in range(6)]
    notes = "## 논의 내용\n" + "".join("- " + task.split(" |")[0] + "\n" for task in tasks)
    doc = dict(id="meeting", title="검증", state="done", created=1700000000, duration=680, peaks=[.1],
               quality="koasr", language="ko", rows=rows, minutes=notes, minutesReview=dict(tasks=tasks, items=[]))
    emit("state", session=doc, history=[doc], sourceVersion="a", minutesStale=False)
    page.click("[data-go=minutes]")
    page.click("#sourceHint summary")
    lists = page.locator("#minutesDialog .reviewList")
    before = lists.evaluate_all("els => els.map(el => { el.scrollTop = el.scrollHeight; return el.scrollTop })")
    assert len(before) == 2 and min(before) > 0
    editor = page.locator("#documentText")
    editor.press("End")
    editor.press("x")
    assert lists.evaluate_all("els => els.map(el => el.scrollTop)") == before
    editor.fill(notes.replace("00:00:50", "00:01:00"))
    page.locator("#sourceHint [data-evidence]").last.click()
    assert page.evaluate("commands.at(-1)") == dict(action="play", start=60, end=65)
    page.locator("#minutesReview [data-review=accept]").nth(4).click()
    assert tasks[4] in editor.input_value()
    assert min(lists.evaluate_all("els => els.map(el => el.scrollTop)")) > 0
    assert not errors, errors


def check_local_run(page):
    errors = mount(page)

    def emit(kind, **kw):
        page.evaluate("event => window.emit(event)", dict(type=kind, **kw))

    def go(action):
        page.locator(f"[data-go={action}]").first.click()

    row = dict(id=0, start=670, end=683, a="자료를 공유하겠습니다.", b="",
               text="자료를 공유하겠습니다.", status="solo")
    doc = dict(id="run", title="검증", state="done", created=1700000000,
               quality="koasr", language="ko", duration=684, rows=[row], peaks=[.1])
    opts = dict(quality="koasr", language="ko", model="primary", modelIDs="primary",
                glossary="", baseURL="https://ai.example.test/v1")
    emit("prefs", opts=opts, keySource="키체인", ready=dict(a=True, b=False), jira=dict(mode="off"))
    emit("state", session=doc, history=[doc], sourceVersion="a")
    go("minutes")
    go("minutesDraft")
    emit("busy", job="minutesDraft")
    attempts = [dict(attempt=n, model=m, outcome=o, elapsedMs=200) for n, m, o in [
        (1, "primary", "timeout"), (2, "primary", "busy"), (3, "GLM-X", "ok"), (1, "primary", "ok")]]
    emit("minutesRun", id="run", readyAt=page.evaluate("Date.now()"),
         stats=dict(attempts=attempts, elapsedMs=28500, revision=False))
    local = "## 후속 작업 (확인 필요)\n- 자료를 공유하겠습니다 〔근거 00:11:10〕 | 미기재 | 차주\n"
    content = "## 안건\n- 운영 검증\n" + local + "## 후속 작업\n"
    emit("draft", id="run", sourceVersion="a", minutes=content)
    emit("busy", job="")
    panel = page.locator("#draftStats")
    assert "2구간 · 요청 4회 · 재시도 1회 · 모델 전환 1회" in panel.inner_text()
    panel.locator("summary").click()
    assert "1구간 3차 · GLM-X" in panel.inner_text() and "2구간 1차 · primary" in panel.inner_text()
    go("previewWiki")
    body = page.input_value("#issueBody")
    assert "운영 검증" in body and all(t not in body for t in ("자료", "GLM-X", "차주", "확인 필요"))
    assert "Jira에서 제외" in page.inner_text("#issueHelp")
    go("backEditor")
    go("saveMinutes")
    saved = page.evaluate("commands.at(-1)")
    assert saved["value"] == content and saved["minutesStats"]["attempts"] == attempts
    assert 28500 <= saved["minutesStats"]["elapsedMs"] < 40000
    emit("minutesSaved", id="run", minutes=content, minutesStats=saved["minutesStats"],
         sourceVersion="b", minutesStale=False)
    go("leaveMinutes")
    go("minutes")
    assert "모델 전환 1회" in panel.inner_text()
    edited = "##\t후속 작업 (확인 필요) ##\n### 운영팀\n- 내부 자료 | 미기재 | 차주\n"
    page.fill("#documentText", "## 안건\n- 운영 검증\n" + edited + "## 후속 작업\n")
    go("previewWiki")
    assert "내부 자료" not in page.input_value("#issueBody")
    assert "Jira에서 제외" in page.inner_text("#issueHelp")
    go("backEditor")
    page.fill("#documentText", local)
    assert page.is_enabled("[data-go=saveMinutes]") and page.is_disabled("[data-go=previewWiki]")
    assert not errors, errors


def run():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        page = browser.new_page(offline=True, viewport={"width": 920, "height": 575})
        errors = mount(page)

        def emit(kind, **kw):
            page.evaluate("event => window.emit(event)", dict(type=kind, **kw))

        def go(action):
            page.locator(f"[data-go={action}]").first.click()

        def commands():
            return page.evaluate("commands.splice(0)")

        assert commands() == [dict(action="boot")]
        opts = dict(quality="koasr", language="ko", model="mock", modelIDs="mock",
                    glossary="", baseURL="https://ai.example.test/v1")
        emit("prefs", opts=opts, keySource="키체인", ready=dict(a=True, b=False), jira=dict(mode="off"))
        spoken = "접근권한 확인 후 일정 조율 부탁드립니다."
        row = dict(id=0, start=0, end=5, a=spoken, b="", text=spoken, status="solo", reason="단독")
        decision = "백업 정책을 최종 확정했습니다"
        commitment = "인프라팀이 다음 주에 복구 훈련을 진행하기로 했습니다"
        rows = [row, dict(row, id=1, start=540, end=545, text=decision, a=decision),
                dict(row, id=2, start=550, end=555, text=commitment, a=commitment)]
        doc = dict(id="sample", title="운영 회의", state="done", created=1700000000,
                   quality="koasr", language="ko", duration=555, rows=rows, peaks=[0.1, 0.5])
        emit("state", session=doc, history=[doc], sourceVersion="a")
        go("minutes")
        editor = page.locator("#documentText")
        editor.fill("직접 작성한 메모")
        go("leaveMinutes")
        assert page.is_visible("#discardNotes")
        go("minutesDraft")
        request = dict(action="minutesDraft", id="sample", instruction="", sourceVersion="a")
        assert page.is_disabled("[data-go=minutesDraft]")
        assert page.is_disabled("[data-go=minutesRevise]")
        sent = commands()
        assert sent == [request], sent
        emit("busy", job="minutesDraft")
        emit("progress", stage="사내 모델 회의록 정리 1/1", progress=0)
        assert "0%" not in page.inner_text("#busyDialog")
        assert "사내 모델 응답 대기 중" in page.inner_text("#stage")
        emit("progress", stage="사내 모델 회의록 정리 2/3", progress=1/3)
        emit("minutesRetry", reason="사내 API 호출 한도에 도달했습니다.", waitMs=5000)
        assert "호출 한도" in page.inner_text("#stage")
        assert "구간 2/3" in page.inner_text("#detail") and "초 후 자동 재시도" in page.inner_text("#detail")
        assert page.is_visible("#busyDialog [data-go=cancel]")
        page.locator("#detail").filter(has_text=re.compile(r"[1-9]\d*초 경과")).wait_for()
        emit("minutesRetry", waitMs=0)
        assert "재시도 1/1" in page.inner_text("#stage") and "구간 2/3" in page.inner_text("#detail")
        assert commands() == []
        emit("progress", stage="원문 대조 중", progress=0.9)
        assert "원문 대조 중" in page.inner_text("#stage") and "90%" not in page.inner_text("#busyDialog")
        emit("minutesCancelled", id="sample")
        emit("busy", job="")
        assert page.is_visible("#draftHint") and "취소" in page.inner_text("#draftHint")
        assert editor.input_value() == "직접 작성한 메모"

        go("minutesRevise")
        assert commands() == [dict(request, action="minutesRevise", value="직접 작성한 메모")]
        emit("busy", job="minutesRevise")
        emit("progress", stage="사내 모델 회의록 정리 1/1", progress=0)
        emit("minutesRetry", reason="사내 모델 서버가 혼잡합니다.", waitMs=60000)
        page.click("#busyDialog [data-go=cancel]")
        assert commands() == [dict(action="cancel")]
        emit("minutesRetry", waitMs=0)
        assert page.inner_text("#stage") == "중단 중" and not page.inner_text("#detail")
        emit("minutesError", id="sample", message="요청을 중단했습니다. 기존 내용을 유지합니다.")
        emit("busy", job="")
        assert editor.input_value() == "직접 작성한 메모" and "중단" in page.inner_text("#draftHint")

        go("minutesDraft")
        assert commands() == [request]
        emit("busy", job="minutesDraft")
        inline = "복구 훈련을 진행하기로 했습니다 〔근거 00:09:10〕 | 인프라팀 | 다음 주"
        draft = ("## 논의 내용\n- 권한 점검 〔근거 00:00:00〕\n\n"
                 f"## 결정 사항\n- {decision} 〔근거 00:09:00〕\n\n## 후속 작업\n- {inline}\n")
        tasks = ["접근권한 확인 〔근거 00:00:00〕 | 미기재 | 미기재", "일정 조율 〔근거 00:00:00〕 | 미기재 | 미기재"]
        items = [dict(section="논의 내용", reason="원문 불일치", rows=[0], text="위험 문구")]
        emit("draft", id="sample", sourceVersion="a", minutes=draft, minutesReview=dict(tasks=tasks, items=items))
        emit("busy", job="")
        assert editor.input_value() == draft
        assert page.is_hidden("#discardNotes") and page.is_visible("[data-go=saveMinutes]")
        assert editor.bounding_box()["y"] + 80 < page.locator("#docFooter").bounding_box()["y"]
        review = page.locator("#minutesReview")
        accept = review.locator("[data-review=accept]")
        assert accept.count() == 2 and accept.first.is_visible()
        play = page.locator("#sourceHint [data-evidence]").first
        if not play.is_visible():
            page.locator("#sourceHint summary").first.click()
        play.click()
        assert commands() == [dict(action="play", start=0, end=5)]

        accept.first.click()
        approved = editor.input_value()
        assert approved.split("## 후속 작업")[1].strip() == f"- {inline}\n- {tasks[0]}"
        assert "위험 문구" not in approved and "일정 조율" not in approved
        go("previousDraft")
        assert editor.input_value() == "직접 작성한 메모" and not accept.count()
        go("previousDraft")
        assert editor.input_value() == approved and accept.count() == 1
        pending = dict(tasks=tasks[1:], items=items)
        go("saveMinutes")
        assert commands() == [dict(action="saveMinutes", id="sample", value=approved,
                                   sourceVersion="a", minutesReview=pending)]
        emit("minutesSaved", id="sample", minutes=approved, sourceVersion="b", minutesReview=pending)
        go("leaveMinutes")
        go("minutes")
        assert editor.input_value() == approved and accept.count() == 1
        assert "일정 조율" in review.inner_text() and "원문 불일치" in review.inner_text()
        evidence = page.locator("#sourceHint")
        if not evidence.locator("[data-evidence]").first.is_visible():
            evidence.locator("summary").click()
        for line, start in [(decision, 540), (inline, 550), (tasks[0], 0)]:
            link = evidence.locator(".reviewRow").filter(has_text=line).locator("[data-evidence]")
            assert link.count() == 1 and "후보" not in link.inner_text()
            link.click()
            assert commands() == [dict(action="play", start=start, end=start+5)]
        markdown = page.evaluate("doc => window.DuetingDocs.render(doc, 'minutes', 'md')",
                                 dict(doc, minutes=approved, minutesReview=pending))
        assert markdown == "# 회의록 · 운영 회의\n\n" + approved
        go("previewWiki")
        wiki = page.input_value("#issueBody")
        assert f"h2. 결정 사항\n* {decision} 〔근거 00:09:00〕" in wiki
        assert wiki.count("|복구 훈련을 진행하기로 했습니다 〔근거 00:09:10〕|인프라팀|다음 주|") == 1
        assert "|접근권한 확인" in wiki and "일정 조율" not in wiki and "위험 문구" not in wiki
        go("backEditor")
        review.locator("[data-review=dismiss]").click()
        review.locator("[data-review=discard]").click()
        assert editor.input_value() == approved and not accept.count()
        assert commands() == [] and not errors, errors
        go("saveMinutes")
        assert commands() == [dict(action="saveMinutes", id="sample", value=approved, sourceVersion="b")]
        editor.fill(approved + "추가 편집")
        emit("minutesSaved", id="sample", minutes=approved, sourceVersion="partial", minutesStale=False,
             markdownError="Markdown 저장에 실패했습니다. 권한을 확인하세요.")
        assert "권한" in page.inner_text("#draftHint") and "Markdown" in page.inner_text("#saveState")
        assert editor.input_value() == approved + "추가 편집"
        go("saveMinutes")
        assert commands() == [dict(action="saveMinutes", id="sample", value=approved + "추가 편집",
                                   sourceVersion="partial")]
        emit("minutesSaved", id="sample", minutes=approved+"추가 편집", sourceVersion="c", minutesStale=False)
        assert "실패" not in page.inner_text("#saveState") and "권한" not in page.inner_text("#draftHint")
        go("leaveMinutes")
        go("minutes")
        assert review.is_hidden()
        editor.fill("유지할 내용")
        go("minutesDraft")
        assert commands() == [dict(request, sourceVersion="c")]
        emit("draft", id="sample", sourceVersion="b", minutes="오래된 응답")
        assert editor.input_value() == "유지할 내용"
        assert "변경" in page.inner_text("#draftHint")
        page.evaluate("""() => {window.__TAURI_INTERNALS__.invoke = async () => {throw Error('not-for-display')}}""")
        go("minutesDraft")
        page.locator("#draftHint").filter(has_text="앱과 통신할 수 없습니다").wait_for()
        assert page.is_enabled("[data-go=minutesDraft]")
        assert editor.input_value() == "유지할 내용" and "not-for-display" not in page.inner_text("body")
        assert not errors, errors
        for width, height in [(920, 575), (1300, 980)]:
            check_task_clicks(browser.new_page(offline=True, viewport={"width": width, "height": height}))
        check_local_run(browser.new_page(offline=True, viewport={"width": 920, "height": 575}))
        check_summary_links(browser.new_page(offline=True, viewport={"width": 1120, "height": 740}))
        check_review_position(browser.new_page(offline=True, viewport={"width": 1120, "height": 740}))
        browser.close()
        print("Minutes cancellation, evidence, review, restoration and Jira preview passed")


if __name__ == "__main__":
    run()
