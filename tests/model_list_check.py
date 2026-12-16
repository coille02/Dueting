"""Optional Playwright check for the model manager using a local mock bridge."""
import os
from pathlib import Path

from playwright.sync_api import sync_playwright


def run():
    ui = Path(__file__).resolve().parents[1] / "ui"
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=os.getenv("CHROME_BIN"), headless=True)
        page = browser.new_page(viewport={"width": 560, "height": 480})
        page.set_default_timeout(2500)
        errors = []
        page.on("pageerror", lambda err: errors.append(str(err)))
        page.set_content("""
          <div class="modalBody" style="width:100%">
            <div class="settingRow"><label for="model">대조 모델</label>
              <select id="model"><option>one</option><option>two</option><option>three</option></select>
            </div>
            <div id="modelManager"></div>
          </div>
        """)
        page.add_style_tag(path=str(ui / "app.css"))
        page.add_script_tag(path=str(ui / "model-list.js"))
        page.add_script_tag(content="""
          const calls = [];
          let job = '';
          function post(action, data = {}) { calls.push({action, ...data}); }
        """)

        def render(opts, key=""):
            page.evaluate("args => ModelList.render(...args)", [opts, key])

        def last():
            return page.evaluate("calls.at(-1)")

        render({"model": "three"})
        assert page.locator("#model option").all_text_contents() == ["one", "two", "three"]
        assert page.input_value("#model") == "three"
        page.click("summary")
        assert page.is_disabled("#modelsFetch")
        for bad in ["two", "a" * 201, "bad id", "<b>test</b>"]:
            page.fill("#modelInput", bad)
            page.click("#modelAdd")
            assert page.text_content("#modelFeedback")
        assert page.evaluate("calls.length") == 0
        new = "provider.example/qwen-v2:fast+4@8bit_test"
        page.fill("#modelInput", new)
        page.press("#modelInput", "Enter")
        assert last() == {"action": "modelAdd", "value": new}
        opts = {"model": new, "modelIDs": "one\n" + new, "baseURL": "https://example.test/v1"}
        render(opts)
        assert page.is_disabled("#modelsFetch")
        assert page.input_value("#model") == new
        page.click("#modelRemove")
        assert last() == {"action": "modelRemove", "value": new}
        render({"model": "", "modelIDs": ""})
        assert page.is_disabled("#model") and page.is_disabled("#modelRemove")
        assert page.input_value("#model") == ""
        page.click("#modelReset")
        assert last() == {"action": "modelReset"}
        render(opts, "키체인")
        assert last() == {"action": "modelReset"}
        page.click("#modelsFetch")
        assert last() == {"action": "modelsFetch"}
        page.evaluate("ids => ModelList.fetched(ids)",
                      ["one", new, "extra", "extra", "<img src=x>", None, "x" * 200])
        assert page.locator("#modelPicker option").all_text_contents() == ["extra", "x" * 200]
        assert not page.locator("#modelManager img").count()
        assert page.evaluate("document.body.scrollWidth <= innerWidth")
        assert last() == {"action": "modelsFetch"}
        page.click("#modelPick")
        assert last() == {"action": "modelAdd", "value": "extra"}
        render({**opts, "modelIDs": new + "\none\nextra"}, "키체인")
        assert page.locator("#modelPicker option").all_text_contents() == ["x" * 200]
        render({**opts, "baseURL": "https://new.example.test"}, "키체인")
        assert page.is_hidden("#modelResults") and not page.locator("#modelPicker option").count()
        page.evaluate("job = 'status'")
        page.click("#modelReset")
        assert last() == {"action": "modelAdd", "value": "extra"}
        assert not errors, errors
        browser.close()
        print("Model selection, validation, add, remove, reset and explicit server picker passed")


if __name__ == "__main__":
    run()
