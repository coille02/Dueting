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
    assert cards.first.locator("button").count() == 2
    assert cards.nth(1).locator("button").count() == 1, cards.nth(1).inner_text()
    assert cards.nth(2).locator("button").count() == 1, cards.nth(2).inner_text()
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
    assert not cards.first.locator("button").count(), cards.first.inner_text()
    assert revised in cards.nth(1).inner_text()
    page.fill("#documentText", "## 안건\n- 로그 보관 비용\n- 보관 비용 조율\n- 로그 보관 기간\n- 보관 보관 검토"
              "\n- 승인 절차 협의\n- 승인 절차 검토 〔근거 00:00:00〕")
    for i in [1, 2, 3]:
        assert not cards.nth(i).locator("button").count(), cards.nth(i).inner_text()
    for i, start in [(0, 20), (4, 10), (5, 0)]:
        link = cards.nth(i).locator("button")
        assert link.count() == 1, cards.nth(i).inner_text()
        assert ("후보" in link.inner_text()) == (i != 5)
        link.click()
        assert page.evaluate("commands.at(-1)") == dict(action="play", start=start, end=start+5)
    page.fill("#documentText", "## 논의 내용\n- 로그 보관 2 건\n- 절차 승인 결제\n- 로그의 보관 비용")
    assert not cards.first.locator("button").count(), cards.first.inner_text()
    assert revised in cards.nth(1).inner_text()
    assert rows[2]["text"] in cards.nth(2).inner_text()
    assert not errors, errors
