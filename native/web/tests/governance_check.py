"""Offline check for the bundled Tauri settings and retention review."""
import os
import time

from smoke import mount, sync_playwright


def run():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"))
        page = browser.new_page(offline=True, viewport={"width": 920, "height": 575})
        errors = mount(page)

        def emit(kind, **kw):
            page.evaluate("event=>window.emit(event)", dict(type=kind, **kw))

        opts = dict(quality="koasr", language="ko", model="", glossary="", allowedOrigins="",
                    blockUpdates=False, blockDownloads=False,
                    updateRepository="https://github.com/coille02/Dueting",
                    retentionDays=dict(audio=0, transcript=0, minutes=0))

        def prefs():
            emit("prefs", opts=opts, ready=dict(a=False, b=False), jira=dict(mode="off"), keySource="")

        history = [
            dict(id="one", title="지난 회의 <img>", created=time.time() - 31 * 86400,
                 duration=8, hasAudio=True, hasText=True, hasMinutes=False),
            dict(id="two", title="어제 회의", created=time.time() - 86400,
                 duration=12, hasAudio=True, hasText=True, hasMinutes=True),
        ]
        emit("state", session={}, history=history)
        prefs()
        page.click("aside [data-go=settings]")
        page.click("#governance summary")
        assert not page.locator("#retentionReview li").count()
        page.fill("#allowedOrigins", "https://api.example\nhttps://jira.example:9443")
        page.fill("#days-audio", "30")
        page.fill("#days-transcript", "60")
        page.fill("#days-minutes", "2")
        page.check("#blockUpdates")
        page.check("#blockDownloads")
        page.fill("#updateRepository", "https://ghe.example/team/app")
        prefs()
        assert page.input_value("#days-audio") == "30"
        page.click("#saveGovernance")
        changes = dict(allowedOrigins="https://api.example\nhttps://jira.example:9443",
                       blockUpdates=True, blockDownloads=True, updateRepository="https://ghe.example/team/app",
                       retentionDays=dict(audio=30, transcript=60, minutes=2))
        assert page.evaluate("commands") == [dict(action="boot"), dict(action="saveGovernance", **changes)]
        opts.update(changes)
        prefs()
        items = page.locator("#retentionReview li")
        assert items.all_text_contents() == ["지난 회의 <img> · 31일 경과 · 녹음"]
        assert not page.locator("#retentionReview img").count()
        assert not page.locator("#updates button:visible").count()
        assert not page.locator("#modelConfig [data-go=prepare]").count()
        emit("minutesSaved", id="one", minutes="## 회의록")
        assert items.all_text_contents() == ["지난 회의 <img> · 31일 경과 · 녹음, 회의록"]
        page.fill("#days-audio", "-1")
        page.click("#saveGovernance")
        assert page.evaluate("commands.length") == 2
        page.click("#resetGovernance")
        assert page.input_value("#days-audio") == "30"
        opts.update(repositoryPinned=True, modelDownloadsPinned=True)
        prefs()
        assert not page.is_editable("#updateRepository")
        assert page.is_disabled("#blockDownloads") and page.is_visible("#downloadHint")
        # The independent auto-Trash opt-in never follows the three reminder ages.
        assert not page.is_checked("#autoTrash")
        assert page.is_disabled("#autoTrashDays")
        opts.update(autoTrashDays=0, autoTrashExempt=[])
        prefs()
        page.click("#keepOptions summary")
        keep = page.locator("#keepRecords input")
        assert keep.count() == 2 and not page.locator("#keepRecords img").count()
        keep.first.check()
        page.check("#autoTrash")
        page.fill("#autoTrashDays", "0")
        page.click("#saveGovernance")
        assert page.evaluate("commands.length") == 2
        page.fill("#autoTrashDays", "45")
        prefs()
        assert keep.first.is_checked() and page.is_checked("#autoTrash")
        page.click("#saveGovernance")
        expected = dict(action="saveGovernance", **changes, autoTrashDays=45, autoTrashExempt=["one"])
        assert page.evaluate("commands.at(-1)") == expected
        prefs()  # Native confirmation declined.
        assert not keep.first.is_checked() and not page.is_checked("#autoTrash")
        opts.update(autoTrashDays=45, autoTrashExempt=["one"], autoTrashReport="휴지통 이동 1건")
        prefs()
        assert keep.first.is_checked() and not keep.last.is_checked()
        assert page.input_value("#autoTrashDays") == "45"
        assert "휴지통 이동 1건" in page.inner_text("#autoTrashReport")
        page.uncheck("#autoTrash")
        page.click("#saveGovernance")
        assert page.evaluate("commands.at(-1)") == {**expected, "autoTrashDays":0}
        assert not errors, errors
        browser.close()
        print("Offline network policy, storage reminders, auto-Trash opt-in and exemptions passed")


if __name__ == "__main__":
    run()
