"""Run after npm run build using Playwright Python and CHROME_BIN if needed.

Exercise the compiled bundle with the Tauri command transport replaced in the
test page. Requests are intercepted offline, including the initial page load.
"""
import os
from pathlib import Path

from playwright.sync_api import sync_playwright


DIST = Path(__file__).resolve().parents[1] / "dist"
ORIGIN = "https://dueting.test/"
MOCK = """
window.commands = [];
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

        def prefs():
            send("prefs", opts=opts, keySource="키체인", ready=dict(a=True, b=True), jira=jira)

        expect("boot")
        send("state", session={}, history=[])
        assert "9.00 GB" in page.inner_text("#homeConfig")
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
        assert "Dueting Rust/Models" in page.inner_text("#models")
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
        send("modelList", ids=["team/fast", "extra", "extra", "<script>"])
        send("busy", job="")
        assert page.locator("#modelPicker option").all_text_contents() == ["extra"]
        page.click("#modelPick")
        expect("modelAdd", value="extra")
        opts.update(modelIDs="team/fast\nextra", model="extra")
        prefs()
        assert page.input_value("#model") == "extra"
        page.select_option("#model", "team/fast")
        expect("opt", key="model", value="team/fast")
        opts["model"] = "team/fast"
        prefs()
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
        send("state", session=doc, history=[doc])
        go("review")
        expect("review", value="")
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
        browser.close()
        print("Compiled Tauri UI, model list, secret prompts, recording, editing and Jira flow passed")


if __name__ == "__main__":
    run()
