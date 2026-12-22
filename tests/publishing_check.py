"""Offline UI integration check. No native credentials, model calls, or Jira writes."""
import os
from pathlib import Path

from playwright.sync_api import sync_playwright


def run():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"), headless=True)
        page = browser.new_page(offline=True, viewport={"width": 920, "height": 575})
        page.set_default_timeout(3000)
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.on("console", lambda m: errors.append(m.text) if m.type == "error" else None)
        page.on("request", lambda r: errors.append(r.url) if not r.url.startswith("file:") else None)
        page.add_init_script("""
          window.calls = [];
          window.webkit = {messageHandlers: {native: {postMessage(m) {calls.push(m)}}}};
        """)
        page.goto((Path(__file__).resolve().parents[1] / "ui/index.html").as_uri())

        def send(event, **args):
            page.evaluate("e => window.receive(e)", {"type": event, **args})

        def go(action, within=""):
            page.locator(f'{within} [data-go="{action}"]').first.click()

        def expect(action, **args):
            calls = page.evaluate("calls.splice(0)")
            assert calls == [{"action": action, **args}], calls

        def quiet():
            assert page.evaluate("calls") == [], page.evaluate("calls")
            assert not errors, errors

        def prefs():
            send("prefs", opts=opts, ready={"a": True, "b": True}, keySource="키체인", jira=jira)

        sid = "meeting1"
        row = dict(id=0, start=0, end=10, a="RAWA", b="RAWB", text="선택 문장",
                   status="check", reason="재확인")
        doc = dict(id=sid, title="운영 회의", rows=[row], state="done", created=1700000000,
                   quality="high", language="ko", duration=10, peaks=[.2, .6, .3])
        opts = dict(quality="high", language="ko", glossary="", model="local-model",
                    modelIDs="local-model", baseURL="https://models.example.test/api")
        jira = dict(mode="off", quick="0", hasHook=False, hasToken=False)
        expect("boot")
        send("state", session=doc, history=[doc], posted="",sourceVersion="v1",minutesStale=False)
        prefs()
        assert page.is_hidden("#issueBtn")
        go("edit")
        page.fill(".editing textarea", "직접 확정한 전사문")
        go("save")
        expect("edit", sessionId=sid, id=0, value="직접 확정한 전사문")
        row.update(text="직접 확정한 전사문", status="manual")
        send("saved", sessionId=sid, row=row,sourceVersion="v2",minutesStale=False)
        go("openMarkdown")
        expect("openMarkdown", id=sid)
        go("minutes")
        assert page.is_disabled("[data-go=saveMinutes]") and page.is_hidden("[data-go=quickPublish]")
        assert "## 회의 개요" in page.input_value("#documentText")
        notes = "## 논의 내용\n점검 범위 확인\n\n## 후속 작업\n- 일정 확인 | 운영팀 | 금요일"
        page.fill("#documentText", notes)
        go("saveMinutes")
        expect("saveMinutes", id=sid, value=notes,sourceVersion="v2")
        send("minutesSaved", id=sid, minutes=notes,sourceVersion="v3",minutesStale=False)
        doc["minutes"] = notes
        assert "저장됨" in page.inner_text("#saveState")
        go("previewWiki")
        body = page.input_value("#issueBody")
        assert "|일정 확인|운영팀|금요일|" in body and "RAW" not in body and row["text"] not in body
        assert page.is_disabled("[data-go=publish]")
        page.click("#wikiRead")
        assert page.is_hidden("#issueBody") and page.is_visible("#wikiPaper")
        assert page.locator("#wikiPaper h2").all_text_contents() == [
            "회의 개요", "안건", "논의 내용", "결정 사항", "후속 작업"]
        assert page.locator("#wikiPaper table").count() == 2
        tasks = page.locator("#wikiPaper table").last
        assert tasks.locator("th").all_text_contents() == ["작업", "담당자", "기한"]
        assert tasks.locator("td").all_text_contents() == ["일정 확인", "운영팀", "금요일"]
        go("wikiCopy")
        expect("wikiCopy", id=sid, value=body)
        page.click("#wikiEdit")
        assert page.input_value("#issueBody") == body
        literal = '<img src="https://example.test/image"> {panel} [~demo]'
        page.fill("#issueBody", literal)
        page.click("#wikiRead")
        assert not page.locator("#wikiPaper img").count()
        assert page.text_content("#wikiPaper") == literal
        page.click("#wikiEdit")
        page.fill("#issueBody", body)
        go("backEditor", "#wikiDialog .footer")
        for kind, expected in [("a", row["a"]), ("b", row["b"]), ("final", row["text"])]:
            page.select_option("#sourceKind", kind)
            assert not page.is_editable("#documentText")
            go("previewWiki")
            for selector in ("#documentText", "#issueBody"):
                text = page.input_value(selector)
                assert expected in text and "점검 범위" not in text
                for other in {row["a"], row["b"], row["text"]} - {expected}:
                    assert other not in text
            go("backEditor", "#wikiDialog .footer")
        page.select_option("#sourceKind", "minutes")
        assert page.input_value("#documentText") == notes
        quiet()

        for action, before, after, request in [
            ("minutesDraft", notes, "## 안건\n일정", "짧게 정리"),
            ("minutesRevise", "## 안건\n일정", "## 안건\n일정 검토", "검토 항목 강조")
        ]:
            page.fill("#instruction", request)
            go(action)
            expect(action, id=sid, instruction=request, sourceVersion="v3",
                   **({"value": before} if action == "minutesRevise" else {}))
            send("busy", job=action)
            send("draft", id=sid, minutes=after)
            send("busy", job="")
            assert page.input_value("#documentText") == after
            assert page.input_value("#previousText") == before
            quiet()
        go("previousDraft")
        assert page.input_value("#documentText") == "## 안건\n일정"
        go("leaveMinutes", "#docFooter")
        assert page.is_visible("#discardNotes")
        go("discardMinutes")
        quiet()

        go("settings", "aside")
        page.click("#modelManager summary")
        page.click("#modelsFetch")
        expect("modelsFetch")
        send("busy", job="modelsFetch")
        send("modelList", ids=["local-model", "team/fast-1", "<script>", "team/fast-1"])
        send("busy", job="")
        assert page.locator("#modelPicker option").all_text_contents() == ["team/fast-1"]
        page.click("#modelPick")
        expect("modelAdd", value="team/fast-1")
        opts.update(model="team/fast-1", modelIDs="local-model\nteam/fast-1")
        prefs()
        assert page.input_value("#model") == "team/fast-1"

        # Only a saved configuration plus the native setup result enables quick posting.
        page.select_option("#jiraMode", "n8n")
        settings = dict(mode="n8n", quick="1", project="OPS", issueType="Task",
                        baseURL="https://jira.example.test", n8nURL="https://flows.example.test",
                        jiraCredentialId="credential-1")
        for field, key in [("jiraURL", "baseURL"), ("projectKey", "project"), ("issueType", "issueType"),
                           ("n8nURL", "n8nURL"), ("jiraCredentialId", "jiraCredentialId")]:
            page.fill("#" + field, settings[key])
        page.check("#quickPost")
        go("jiraSettings")
        expect("jiraSettings", settings=settings)
        target = "https://jira.example.test  ·  OPS  ·  Task\n경유 서버  https://flows.example.test"
        jira.update(settings, target=target)
        prefs()
        send("jiraConfigured", posted="")
        assert page.is_disabled("[data-go=jiraCheck]")
        go("n8nSetup")
        expect("n8nSetup", value="")
        send("busy", job="n8nSetup")
        assert page.is_hidden("#busyDialog [data-go=cancel]")
        jira.update(workflowId="42", hasHook=True)
        prefs()
        send("busy", job="")
        go("jiraCheck")
        expect("jiraCheck", value="")
        go("prefsDone", "#prefs .footer")
        go("issue")
        assert page.is_visible("#wikiDialog") and page.input_value("#issueBody") == body
        assert page.text_content("#issueDestination") == target
        edited = "h2. 결정 사항\n* 공개 가능한 내용만\n"
        page.fill("#issueSummary", "운영 회의 결과")
        page.fill("#issueBody", edited)
        go("backEditor", "#wikiDialog .footer")
        assert page.is_hidden("[data-go=quickPublish]"), "Quick post would lose the redaction"
        page.select_option("#sourceKind", "b")
        go("previewWiki")
        assert "RAWB" in page.input_value("#issueBody")
        go("backEditor", "#wikiDialog .footer")
        page.select_option("#sourceKind", "minutes")
        go("previewWiki")
        assert page.input_value("#issueBody") == edited
        page.click("#wikiRead")
        assert page.inner_text("#wikiPaper li") == "공개 가능한 내용만"
        quiet()
        go("publish")
        expect("publish", id=sid, target=target, summary="운영 회의 결과", description=edited, quick=False,source="minutes",sourceVersion="v3")
        send("busy", job="n8nCreate")
        assert page.is_hidden("#busyDialog [data-go=cancel]")
        send("published", key="OPS-42")
        send("busy", job="")
        assert page.is_hidden("#wikiDialog") and "OPS-42" in page.inner_text("#lastIssue")
        assert page.is_hidden("[data-go=quickPublish]")
        go("leaveMinutes", "#docFooter")
        send("state", session=doc, history=[doc], posted="OPS-42")
        go("minutes")
        assert page.is_hidden("[data-go=quickPublish]")
        go("leaveMinutes", "#docFooter")

        send("state", session={**doc, "id": "other"}, history=[doc], posted="",sourceVersion="v4",minutesStale=False)
        go("minutes")
        quiet()
        go("quickPublish")
        expect("publish", id="other", target=target, summary="[회의록] 운영 회의", description=body, quick=True,source="minutes",sourceVersion="v4")
        quiet()
        go("leaveMinutes", "#docFooter")
        for label, changes in [
            ("일부 전사", dict(state="partial")),
            ("녹음 중단", dict(recordingInterrupted=True)),
            ("재확인", dict(rows=[dict(row,status="check")])),
            ("재확인", dict(rows=[dict(row,status="solo",text="")])),
            ("동시 발화", dict(rows=[dict(row,speakerOverlap=True)])),
            ("원문 대조 필요",dict(minutes="## 결정 사항\n- 배포 예정 〔원문 대조 필요〕")),
            ("원문 대조 필요",dict(minutes="## 결정 사항\n- 배포 예정 〔근거 99:00:00〕")),
            ("회의록", dict()),
        ]:
            send("state",session=dict(doc,**changes),history=[],posted="",sourceVersion="v5",
                 minutesStale=not changes)
            go("minutes")
            assert page.is_hidden("[data-go=quickPublish]"),label
            go("previewWiki")
            assert label in page.inner_text("#issueHelp"),(label,page.inner_text("#issueHelp"))
            assert page.is_enabled("[data-go=publish]")
            go("backEditor", "#wikiDialog .footer")
            go("leaveMinutes", "#docFooter")
        mixed=dict(doc,rows=[row,dict(row,id=1,start=11,end=20,b="",bSkipped=True,status="solo")])
        send("state",session=mixed,history=[],posted="",sourceVersion="v6",minutesStale=False)
        go("minutes")
        page.select_option("#sourceKind","b")
        assert page.is_hidden("[data-go=quickPublish]")
        assert "일부 구간" in page.input_value("#documentText")
        page.select_option("#sourceKind","minutes")
        page.fill("#documentText","## 결정 사항\n- 배포 보류 〔근거 00:00:00〕")
        assert page.is_hidden("[data-go=quickPublish]")
        page.locator("#sourceHint summary").click()
        page.locator("#sourceHint button").first.click()
        expect("play", start=0,end=10)
        go("previewWiki")
        send("state",session=dict(mixed,rows=[dict(row,text="새 원문")]),history=[],posted="",
             sourceVersion="v7",minutesStale=True)
        assert page.is_disabled("[data-go=publish]")
        quiet()
        browser.close()
        print("Offline document editor, source isolation, AI revision, models, n8n and Jira bridge passed")


if __name__ == "__main__":
    run()
