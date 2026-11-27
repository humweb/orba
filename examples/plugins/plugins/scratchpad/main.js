// Asks for saved settings, so its count survives restarting the app.
import { View, div } from "gpui-kit";
import { v_flex } from "gpui-base";
import { Button } from "gpui-component";

const KEY = "saves";

export default class Scratchpad extends View {
  init() {
    this.saves = Number(localStorage.getItem(KEY) ?? 0);
  }

  render(cx) {
    return v_flex()
      .size_full()
      .items_start()
      .p(24)
      .gap(12)
      .text_color(cx.theme().colors.foreground)
      .child(div().text_lg().child("Scratchpad"))
      .child(div().child(`Saved ${this.saves} times, remembered between launches`))
      .child(
        new Button("scratchpad-save").label("Save").on_click((_event, cx) => {
          this.saves += 1;
          localStorage.setItem(KEY, String(this.saves));
          cx.notify();
        }),
      );
  }
}
