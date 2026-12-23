from smoke import mount


def check_summary_links(page):
    errors = mount(page)
    rows = [dict(id=i, start=i*10, end=i*10+5, a=t, b="", bSkipped=True, text=t, status="solo")
            for i, t in enumerate(["일정을 조율합니다.", "로그 보관 기간을 논의했습니다.",
                                   "로그 보관 비용을 논의했습니다."])]
    notes = ("## 안건\n- 로그 보관\n## 논의 내용\n- 로그 보관 기간 협의\n"
             "- 로그 보관 비용 검토\n- 무관한 안건\n- 일정을 조율합니다. 〔근거 00:00:00〕\n"
             "## 후속 작업\n- 로그 보관 | 지호 | 미기재")
    doc = dict(id="sources", title="회의", state="done", minutes=notes, rows=rows,
               duration=25, created=1700000000, quality="koasr", language="ko", peaks=[.1])
    page.evaluate("e => window.emit(e)", dict(type="state", session=doc, history=[doc], sourceVersion="a", minutesStale=False))
    page.locator("[data-go=minutes]").first.click()
    hint = page.locator("#sourceHint")
    hint.locator("summary").click()
    cards = hint.locator(".reviewRow")
    assert cards.count() == 5, hint.inner_text()
    assert "후보" in cards.nth(1).inner_text()
    cards.nth(1).locator("button").first.click()
    assert page.evaluate("commands.at(-1)") == dict(action="play", start=10, end=15)
    cards.nth(2).locator("button").first.click()
    assert page.evaluate("commands.at(-1)") == dict(action="play", start=20, end=25)
    assert not cards.nth(3).locator("button").count()
    assert "후보" not in cards.nth(4).inner_text()
    assert page.locator("#documentText").first.input_value() == notes
    page.click("[data-go=leaveMinutes]")
    page.locator("#rows [data-go=edit]").nth(1).click()
    revised = "결제 승인 절차를 논의했습니다."
    page.locator("#rows textarea").fill(revised)
    page.click("#rows [data-go=save]")
    page.evaluate("e => window.emit(e)", dict(type="saved", sessionId=doc["id"], sourceVersion="b",
                  row=dict(rows[1], text=revised, status="manual"), minutesStale=False))
    page.click("[data-go=minutes]")
    page.fill("#documentText", "## 논의 내용\n- 로그 보관 기간 협의\n- 결제 승인 절차 협의")
    hint.locator("summary").click()
    assert rows[1]["text"] not in hint.inner_text()
    assert revised in cards.nth(1).inner_text()
    assert not errors, errors
