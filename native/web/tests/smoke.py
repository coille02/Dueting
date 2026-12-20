"""Run after npm run build using Playwright Python and CHROME_BIN if needed.

Exercise the compiled bundle with the Tauri command transport replaced in the
test page. Requests are intercepted offline, including the initial page load.
"""
import os
from pathlib import Path

from playwright.sync_api import expect as expect_ui, sync_playwright


DIST = Path(__file__).resolve().parents[1] / "dist"
ORIGIN = "https://dueting.test/"
MOCK = """
window.commands = [];
window.updateCalls = [];
window.latest = "v2.0.0-preview.7";
window.__TAURI_INTERNALS__ = {
    transformCallback(fn) {
        window.emit = payload => fn({event: "dueting", id: 1, payload});
        return 1;
    },
    async invoke(cmd, args) {
        if (cmd === "plugin:event|listen" && args.event === "dueting") {
            window.subscribed = true;
            return 1;
        }
        if (["check_update", "download_update", "open_releases"].includes(cmd)) {
            updateCalls.push({cmd, ...args});
            if (cmd === window.failUpdate) throw new Error("private-error");
            if (cmd === "check_update") return window.latest;
            if (cmd === "download_update") return new Promise(resolve => window.finishDownload = resolve);
            return;
        }
        if (cmd !== "dispatch" || !window.subscribed) throw new Error("Unexpected command");
        commands.push(args.message);
    }
};
"""


def mount(page):
    failures = []
    page.set_default_timeout(4000)
    page.on("pageerror", lambda error: failures.append(str(error)))
    page.on("console", lambda m: failures.append(m.text) if m.type == "error" else None)
    files = {ORIGIN: DIST / "index.html"}
    for path in (DIST / "assets").iterdir():
        files[ORIGIN + "assets/" + path.name] = path

    def route(request):
        url = request.request.url
        if url not in files:
            failures.append(url)
            request.abort()
            return
        request.fulfill(path=files[url], headers={
            "Content-Security-Policy": "default-src 'self'; style-src 'self' 'unsafe-inline'; "
                                       "img-src 'self' data:; object-src 'none'; form-action 'none'"
        })

    page.route("**/*", route)
    page.add_init_script(MOCK)
    page.goto(ORIGIN)
    page.wait_for_function("window.commands.length === 1")
    return failures


def check_updates(page):
    failures = mount(page)
    assert page.evaluate("updateCalls") == []
    page.click("aside [data-go=settings]")
    page.click("#prefs .updateLink")
    assert page.locator("#updates").evaluate("el => el === document.activeElement")
    automatic = page.get_by_role("checkbox", name="앱을 시작할 때 자동으로 확인")
    check = page.get_by_role("button", name="업데이트 확인")
    status = page.locator("#updates [role=status]")
    assert not automatic.is_checked()
    page.evaluate("window.latest = null")
    check.click()
    status.get_by_text("새 버전이 없습니다").wait_for()
    page.evaluate("window.failUpdate = 'check_update'")
    check.click()
    status.get_by_text("확인할 수 없습니다").wait_for()
    assert "private-error" not in page.content()
    page.get_by_role("button", name="릴리스 페이지 열기").click()
    assert page.evaluate("updateCalls") == [dict(cmd="check_update"), dict(cmd="check_update"),
                                             dict(cmd="open_releases")]
    page.evaluate("window.failUpdate = null; window.latest = 'v2.0.0-preview.7'")
    check.click()
    offer = page.get_by_role("button", name="DMG 받기 및 열기")
    offer.wait_for()
    page.wait_for_function("""() => {
        const body = document.querySelector('#prefs .modalBody').getBoundingClientRect()
        const button = document.querySelector('.updateOffer button').getBoundingClientRect()
        return button.top >= body.top && button.bottom <= body.bottom
    }""")
    automatic.check()
    page.reload()
    page.wait_for_selector("aside .updateBadge")
    assert not page.is_visible("dialog")
    assert page.evaluate("updateCalls") == [dict(cmd="check_update")]
    page.click("aside [data-go=settings]")
    assert automatic.is_checked()
    assert "v2.0.0-preview.7" in status.inner_text()
    page.evaluate("window.failUpdate = 'download_update'")
    page.get_by_role("button", name="DMG 받기 및 열기").click()
    status.get_by_text("준비하지 못했습니다").wait_for()
    assert "private-error" not in page.content()
    page.evaluate("window.failUpdate = null")
    page.get_by_role("button", name="다시 시도", exact=True).click()
    assert check.is_disabled() and status.locator("button").is_disabled()
    assert page.evaluate("updateCalls.slice(1)") == [dict(cmd="download_update", tag="v2.0.0-preview.7")] * 2
    page.evaluate("finishDownload()")
    status.get_by_text("응용 프로그램 폴더", exact=False).wait_for()
    automatic.uncheck()
    page.reload()
    page.wait_for_function("window.commands.length === 1")
    assert page.evaluate("updateCalls") == []
    assert not failures, failures


def run():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        page = browser.new_page(offline=True, viewport={"width": 960, "height": 635})
        failures = mount(page)

        def send(kind, **data):
            page.evaluate("event => window.emit(event)", {"type": kind, **data})

        def expect(action=None, **data):
            assert page.evaluate("commands.splice(0)") == ([dict(action=action, **data)] if action else [])
            assert not failures, failures

        def go(action, scope=""):
            page.locator(f'{scope} [data-go="{action}"]').first.click()

        opts = dict(quality="high", language="ko", model="team/fast", modelIDs="team/fast",
                    glossary="", baseURL="https://ai.example.test/v1")
        jira = dict(mode="off")

        def prefs(a=True, b=True):
            send("prefs", opts=opts, keySource="키체인", ready=dict(a=a, b=b), jira=jira)

        expect("boot")
        send("state", session={}, history=[])
        assert "9.00 GB" in page.inner_text("#homeConfig")
        assert page.is_checked("#homeConfig input[value=balanced]")
        page.check("#homeConfig input[value=qwen]")
        expect("opt", key="quality", value="qwen")
        opts["quality"] = "qwen"
        prefs(False, False)
        assert "4.70 GB" in page.inner_text("#homeConfig")
        assert "Qwen3-ASR 1.7B" in page.inner_text("#homeConfig")
        assert "Cohere" not in page.inner_text("#homeConfig .modelPair")
        page.check("#homeConfig input[value=koasr]")
        expect("opt", key="quality", value="koasr")
        opts["quality"] = "koasr"
        prefs(False, False)
        assert "0.94 GB" in page.inner_text("#homeConfig")
        assert "KoASR Nano 450M" in page.inner_text("#homeConfig .modelPair")
        assert "koasr-nano-450m" in page.locator("#modelConfig").text_content()
        go("prepare", "#homeConfig")
        expect("prepare", value="")
        prefs(b=False)
        assert page.locator("#homeConfig .modelName").count() == 1
        assert not page.locator("#homeConfig [data-go=prepare]").count()
        assert "모델 검사 및 복구" in page.locator("#modelConfig [data-go=prepare]").text_content()
        page.check("#homeConfig input[value=koasr_dual]")
        expect("opt", key="quality", value="koasr_dual")
        opts["quality"] = "koasr_dual"
        prefs(a=False)
        assert "5.24 GB" in page.inner_text("#homeConfig")
        assert "B만 설치" in page.inner_text("#homeConfig")
        assert "koasr-nano-450m" not in page.locator("#modelConfig").text_content()
        prefs()
        assert page.locator("#homeConfig .modelName .ok").count() == 2
        assert not page.locator("#homeConfig [data-go=prepare]").count()
        page.check("#homeConfig input[value=fast]")
        expect("opt", key="quality", value="fast")
        opts["quality"] = "fast"
        prefs(False, False)
        assert "4.30 GB" in page.inner_text("#homeConfig")
        go("prepare", "#homeConfig")
        expect("prepare", value="")
        prefs(b=False)
        assert page.locator("#homeConfig .modelName").count() == 1
        assert not page.locator("#homeConfig [data-go=prepare]").count()
        opts["quality"] = "high"
        prefs()
        for job in ("prepare", "transcribe", "review", "import", "n8nSetup"):
            send("busy", job=job)
            assert page.is_visible("#busyDialog [data-go=cancel]") == (job in ("prepare", "transcribe"))
            send("busy", job="")
        go("record")
        expect("record", value="")
        send("pending")
        send("recording", seconds=5, paused=False, level=.7)
        assert page.inner_text("#recTime") == "00:00:05"
        go("finish")
        expect("finish", value="")
        send("state", session={}, history=[])
        go("settings", "aside")
        assert page.title() == "Dueting"
        assert "Dueting 2.0.0 · 빌드 10" in page.inner_text("#prefs .footer")
        assert "앱 데이터 폴더의 Models" in page.inner_text("#models")
        assert "Dueting Rust" not in page.inner_text("body")
        opts["quality"] = "koasr_dual"
        prefs()
        assert "모델 검사 및 복구" in page.inner_text("#modelConfig")
        assert "Hugging Face" in page.inner_text("#modelConfig")
        go("prepare", "#modelConfig")
        expect("prepare", value="")
        opts["quality"] = "high"
        prefs()
        panel = page.locator("#localGlossaryPanel > summary")
        panel.click()
        assert not page.is_checked("#shareGlossary")
        page.check("#localGlossary")
        page.set_input_files("#glossaryFile", {
            "name":"sample.csv", "mimeType":"text/csv",
            "buffer":"term,aliases,domain\nDemoPay,데모페이,결제".encode()
        })
        custom = "DemoPay\t데모페이\t결제"
        expect_ui(page.locator("#customGlossary")).to_have_value(custom)
        page.click("#saveGlossary")
        expect("saveGlossary", custom=custom, enabled=True, usePublic=True, share=False)
        opts.update(localGlossary=True, publicGlossary=True, customGlossary=custom, shareGlossary=False)
        prefs()
        send("glossarySaved")
        panel.click()
        new_model = "DeepSeek-V4.1-Flash-1214"
        opts["modelIDs"] = "team/fast\n" + new_model
        prefs()
        assert page.input_value("#model") == "team/fast"
        page.select_option("#model", new_model)
        expect("opt", key="model", value=new_model)
        opts["model"] = new_model
        prefs()
        assert page.input_value("#model") == new_model
        page.click("#modelManager summary")
        page.fill("#modelInput", "invalid id")
        page.click("#modelAdd")
        assert page.inner_text("#modelFeedback")
        expect()
        page.fill("#modelInput", "team/test")
        page.press("#modelInput", "Enter")
        expect("modelAdd", value="team/test")
        page.click("#modelsFetch")
        expect("modelsFetch")
        send("busy", job="modelsFetch")
        send("modelList", ids=["team/fast", "extra", "extra", "<script>", new_model])
        send("busy", job="")
        assert page.locator("#modelPicker option").all_text_contents() == [
            "등록됨 · team/fast", "신규 · extra", f"사용 중 · {new_model}"]
        page.fill("#modelSearch", "1214")
        assert page.is_disabled("#modelPick")
        page.fill("#modelSearch", "missing")
        assert not page.is_visible("#modelPicker")
        assert "일치하는 모델이 없습니다" in page.inner_text("#modelResults")
        page.fill("#modelSearch", " ExTrA ")
        assert page.input_value("#modelPicker") == "extra"
        assert page.inner_text("#modelMatches") == "1 / 3개"
        expect()  # A search never transmits the query or changes the active model.
        page.press("#modelSearch", "Enter")
        expect("modelAdd", value="extra")
        opts.update(modelIDs=opts["modelIDs"] + "\nextra", model="extra")
        prefs()
        assert page.input_value("#model") == "extra"
        page.fill("#modelSearch", "TEAM/")
        page.click("#modelPick")
        expect("opt", key="model", value="team/fast")
        opts["model"] = "team/fast"
        prefs()
        assert page.is_disabled("#modelPick")
        page.click("#modelsFetch")
        expect("modelsFetch")
        assert not page.locator("#modelResults").count()
        send("busy", job="modelsFetch")
        send("busy", job="")
        assert not page.locator("#modelResults").count()
        page.click("#modelRemove")
        expect("modelRemove", value="team/fast")

        go("key")
        assert page.get_attribute("#credential", "type") == "password"
        assert page.text_content("#credentialDestination") == opts["baseURL"]
        page.fill("#credential", "Bearer test")
        page.press("#credential", "Enter")
        assert page.is_visible("#credentialDialog [role=alert]")
        page.press("#credential", "Escape")
        expect()
        assert not page.locator("#credential").count()
        go("key")
        assert not page.input_value("#credential")
        page.fill("#credential", "dummy-key")
        page.press("#credential", "Enter")
        expect("key", value="", secret="dummy-key", destination=opts["baseURL"])
        assert "dummy-key" not in page.content()

        jira.update(mode="n8n", project="OPS", issueType="Task", baseURL="https://tracker.example.test",
                    n8nURL="https://flow.example.test", hasToken=True, quick="1",
                    target="https://tracker.example.test · OPS · Task\n경유 서버 https://flow.example.test")
        prefs()
        go("jiraToken")
        page.fill("#credential", "dummy-pat")
        page.click("#credentialDialog button.primary")
        expect("jiraToken", value="", secret="dummy-pat", destination=jira["baseURL"])
        go("n8nSetup")
        assert page.text_content("#credentialDestination") == jira["target"]
        assert "Jira 토큰" in page.inner_text("#credentialDialog .sensitive")
        page.fill("#credential", "dummy-key")
        jira["jiraCredentialId"] = "existing"
        prefs()
        page.click("#credentialDialog button.primary")
        expect()  # Credential changed during approval.
        go("n8nSetup")
        assert "existing" in page.inner_text("#credentialDialog")
        page.fill("#credential", "dummy-n8n")
        page.click("#credentialDialog button.primary")
        expect("n8nSetup", value="", secret="dummy-n8n", destination=jira["target"],
               jiraCredentialId="existing")
        jira.update(workflowId="42", hasHook=True)
        prefs()
        go("prefsDone")

        row = dict(id=0, start=0, end=5, a="15대", b="50대", text="15대", status="check", reason="숫자 확인")
        doc = dict(id="sample", title="운영 회의", state="done", created=1700000000, quality="high",
                   language="ko", duration=5, rows=[row], peaks=[.1, .5])
        send("state", session=dict(doc, state="ready", rows=[]), history=[])
        page.check("#docConfig input[value=balanced]")
        expect("opt", key="quality", value="balanced")
        opts["quality"] = "balanced"
        prefs(b=False)
        assert "A만 설치" in page.inner_text("#docConfig")
        assert page.is_visible("#docConfig [data-go=prepare]")
        page.check("#docConfig input[value=fast]")
        expect("opt", key="quality", value="fast")
        opts["quality"] = "fast"
        prefs(b=False)
        assert not page.locator("#docConfig [data-go=prepare]").count()
        go("transcribe", "#docConfig")
        expect("transcribe", value="")
        solo = dict(row, a="시작합니다", b="", bSkipped=True, text="시작합니다", status="solo", reason="단독")
        send("state", session=dict(doc, quality="fast", rows=[solo]), history=[])
        go("applyGlossary", "#tools")
        expect("applyGlossary", id="sample")
        fixed = dict(solo, a="데모페이", beforeGlossary="데모페이", text="DemoPay")
        send("state", session=dict(doc, quality="fast", rows=[fixed]), history=[])
        assert "데모페이" in page.inner_text("#rows .glossary-change")
        assert "DemoPay" in page.inner_text("#rows .result")
        go("undoGlossary", "#tools")
        expect("undoGlossary", id="sample")
        send("state", session=dict(doc, quality="fast", rows=[solo]), history=[])
        assert not page.locator("#rows .glossary-change").count()
        assert "Qwen" not in page.inner_text("#docHead")
        assert page.inner_text("#rows .tag") == "단독 전사"
        assert page.inner_text("[data-filter=pending]") == "재확인 0"
        assert page.locator("#rows .candidate").count() == 1
        assert not page.locator("#rows mark, #tools [data-go=review]").count()
        go("minutes", "#docTools")
        assert page.is_disabled("#sourceKind option[value=b]")
        go("leaveMinutes")
        send("state", session=dict(doc, quality="qwen", rows=[solo]), history=[])
        assert "Qwen3-ASR 1.7B" in page.inner_text("#docHead")
        assert "Cohere" not in page.inner_text("#tools")
        assert "Qwen3-ASR 1.7B" in page.locator("#rows .candidate").text_content()
        assert not page.locator("#tools [data-go=review]").count()
        send("state", session=dict(doc, quality="koasr", rows=[solo]), history=[])
        assert "KoASR Nano 450M" in page.inner_text("#docHead")
        assert "KoASR Nano 450M" in page.locator("#rows .candidate").text_content()
        assert not page.locator("#tools [data-go=review]").count()
        send("state", session=dict(doc, quality="koasr_dual"), history=[])
        candidates = page.locator("#rows .candidate b").all_text_contents()
        assert len(candidates) == 2
        assert "Cohere Transcribe 2.0" in candidates[0] and "KoASR Nano 450M" in candidates[1]
        assert page.is_visible("#tools [data-go=review]")
        empty = dict(solo, a="", text="", status="empty")
        send("state", session=dict(doc, quality="fast", rows=[empty]), history=[])
        assert page.inner_text("[data-filter=pending]") == "재확인 1"
        send("state", session=dict(doc, quality="fast", rows=[solo]), history=[])
        page.select_option("#tools [data-opt=quality]", "balanced")
        expect("opt", key="quality", value="balanced")
        opts["quality"] = "balanced"
        prefs()
        assert "Qwen" not in page.inner_text("#docHead")
        go("transcribe", "#tools")
        expect("transcribe", value="")
        mixed = dict(doc, quality="balanced", duration=10, rows=[solo, dict(row, id=1, start=5, end=10)])
        send("state", session=mixed, history=[])
        assert page.inner_text("[data-filter=pending]") == "재확인 1"
        go("minutes", "#docTools")
        page.select_option("#sourceKind", "b")
        second = page.input_value("#documentText")
        assert "50대" in second and "인식 결과 없음" not in second
        go("leaveMinutes")
        page.click("[data-filter=pending]")
        assert page.locator("#rows .segment").count() == 1
        assert page.locator("#rows .candidate").count() == 2
        page.fill("#query", "15")
        send("state", session=dict(doc, quality="light"), history=[])
        assert page.input_value("#query") == ""
        assert page.locator("[data-filter=all].on").count() == 1
        assert "Nano" in page.inner_text("#docHead")
        assert "Qwen3-ASR 0.6B" in page.inner_text("#docHead")
        opts["quality"] = "high"
        prefs()
        send("state", session=doc, history=[doc])
        go("review")
        expect("review", id="sample")
        page.click("[data-pick=b]")
        expect("edit", id=0, value="50대")
        send("saved", row=dict(row, status="manual", text="50대"))
        go("minutes", "#docTools")
        notes = "## 후속 작업\n- 일정 확인 | 운영팀 | 금요일"
        page.fill("#documentText", notes)
        diagnostic = page.locator("#minutesDialog [role=alert]")
        message = "회의록 2/3 · 논의 내용의 숫자와 단위를 확인하세요."
        go("minutesDraft")
        expect("minutesDraft", id="sample", instruction="")
        send("busy", job="minutesDraft")
        send("minutesError", id="other", message=message)
        assert not diagnostic.is_visible()
        send("minutesError", id="sample", message=message)
        send("busy", job="")
        assert diagnostic.is_visible() and diagnostic.inner_text() == message
        assert page.input_value("#documentText") == notes
        expect()
        go("minutesRevise")
        expect("minutesRevise", id="sample", instruction="", value=notes)
        assert not diagnostic.is_visible()
        send("busy", job="minutesRevise")
        send("minutesError", id="sample", message=message)
        send("busy", job="")
        assert diagnostic.is_visible()
        page.fill("#documentText", notes + " 추가")
        assert not diagnostic.is_visible()
        page.fill("#documentText", notes)
        go("minutesRevise")
        expect("minutesRevise", id="sample", instruction="", value=notes)
        send("busy", job="minutesRevise")
        send("draft", id="sample", minutes="점검 8시간")
        send("busy", job="")
        assert not diagnostic.is_visible()
        assert page.input_value("#documentText") == "점검 8시간"
        assert page.input_value("#previousText") == notes
        go("previousDraft")
        assert page.input_value("#documentText") == notes
        expect()
        go("saveMinutes")
        expect("saveMinutes", value=notes, id="sample")
        send("minutesSaved", minutes=notes, id="sample")
        go("previewWiki")
        assert "|일정 확인|운영팀|금요일|" in page.input_value("#issueBody")
        page.fill("#issueBody", "h2. 검토 완료")
        go("publish")
        expect("publish", id="sample", description="h2. 검토 완료", summary="[회의록] 운영 회의",
               target=jira["target"], quick=False)
        check_updates(browser.new_page(offline=True, viewport={"width": 920, "height": 575}))
        browser.close()
        print("Compiled Tauri UI, updates, model list, secret prompts, recording, editing and Jira flow passed")


if __name__ == "__main__":
    run()
